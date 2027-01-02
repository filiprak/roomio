//! What happens when you point, click and drag on the plan. No GPUI in here:
//! positions come in as pixels, edits go out through the [`Store`].

use roomio_core::geom::{self, Pt, pt};
use roomio_core::snap::{SnapOptions, Snapped, snap_item, snap_point};
use roomio_core::{
    Command, Floor, Id, Item, Layout, Model, OpeningKind, Project, WALL_THICKNESS, Wall,
};
use roomio_store::Store;
use std::rc::Rc;

/// Pixels within which things can be grabbed and snapped to.
const GRAB: f64 = 9.0;
/// Pixels the pointer may wander during a click.
const CLICK: f64 = 4.0;
/// Pixels from an item's edge to its rotation handle.
pub const HANDLE: f64 = 22.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Tool {
    #[default]
    Select,
    Room,
    Wall,
    Opening(OpeningKind),
    /// Giving part of a floor another surface.
    Patch,
    /// Placing the furniture model with this key.
    Place(String),
    /// Marking a known distance on the plan image.
    Scale,
}

/// Where on the plan the window is looking.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub center: Pt,
    /// Pixels per millimetre.
    pub scale: f64,
    pub size: Pt,
}

impl View {
    pub fn to_screen(&self, p: Pt) -> Pt {
        (p - self.center) * self.scale + self.size * 0.5
    }
    pub fn to_plan(&self, s: Pt) -> Pt {
        (s - self.size * 0.5) * (1.0 / self.scale) + self.center
    }
    /// Zooms while keeping the plan under `at` in place.
    pub fn zoom(&mut self, factor: f64, at: Pt) {
        let fixed = self.to_plan(at);
        self.scale = (self.scale * factor).clamp(0.004, 2.0);
        self.center = self.center + fixed - self.to_plan(at);
    }
    pub fn pan(&mut self, by: Pt) {
        self.center = self.center - by * (1.0 / self.scale);
    }
}

/// What is held down while pressing the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hold {
    #[default]
    Nothing,
    /// Moves the view, whatever is there.
    Look,
    /// Clicks change what else is selected.
    Add,
    /// Drags move things. Without it they never do, so that looking around
    /// cannot rearrange the apartment by accident.
    Move,
}

#[derive(Debug, Clone)]
enum Drag {
    Pan,
    /// Selects this when clicked, looks around when dragged.
    Pick {
        id: Id,
    },
    Item {
        id: Id,
        grab: Pt,
    },
    Turn {
        id: Id,
    },
    Opening {
        id: Id,
        grab: f64,
    },
    Wall {
        id: Id,
    },
    Corner {
        from: Pt,
    },
    Room {
        id: Id,
    },
    /// Drawing with the button held.
    Draw,
}

struct Press {
    screen: Pt,
    plan: Pt,
    last: Pt,
    moved: bool,
    drag: Drag,
}

pub struct Editor {
    pub store: Store,
    pub floor: Id,
    pub tool: Tool,
    /// What is selected, in the order it was picked.
    selection: Vec<Id>,
    pub view: View,
    /// Where the pointer snapped to, for drawing tools.
    pub snap: Option<Snapped>,
    /// Start of the wall or room being drawn.
    pub start: Option<Pt>,
    /// Second point of the distance being marked on the plan image.
    pub end: Option<Pt>,
    /// A measurement typed while drawing.
    pub typed: String,
    pub grid: bool,
    /// Why the last thing could not be done.
    pub problem: Option<String>,
    /// Changes whenever the visible project does.
    pub stamp: u64,
    pointer: Pt,
    press: Option<Press>,
    /// Edit being shown but not saved yet, and the project with it applied.
    pending: Vec<Command>,
    preview: Option<Project>,
    /// The model being placed, if the project does not have it yet.
    bringing: Option<Model>,
    layout: Rc<Layout>,
    /// The selection as other processes know it.
    published: Option<Vec<Id>>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        // Should this fail, others still notice that the app is gone.
        let _ = self.store.withdraw_selection();
    }
}

impl Editor {
    pub fn new(store: Store) -> Self {
        let floor = store.project().floors[0].id;
        let mut editor = Self {
            store,
            floor,
            tool: Tool::Select,
            selection: Vec::new(),
            view: View { center: pt(0.0, 0.0), scale: 0.1, size: pt(800.0, 600.0) },
            snap: None,
            start: None,
            end: None,
            typed: String::new(),
            grid: true,
            problem: None,
            stamp: 0,
            pointer: Pt::default(),
            press: None,
            pending: Vec::new(),
            preview: None,
            bringing: None,
            layout: Rc::default(),
            published: None,
        };
        editor.changed();
        editor
    }

    /// The project as it should be shown, including an edit in progress.
    pub fn project(&self) -> &Project {
        self.preview.as_ref().unwrap_or_else(|| self.store.project())
    }

    pub fn floor(&self) -> &Floor {
        let p = self.project();
        p.floor(self.floor).unwrap_or(&p.floors[0])
    }

    pub fn layout(&self) -> Rc<Layout> {
        self.layout.clone()
    }

    pub fn is_dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|p| p.moved)
    }

    pub fn is_panning(&self) -> bool {
        matches!(&self.press, Some(Press { moved: true, drag: Drag::Pan | Drag::Pick { .. }, .. }))
    }

    /// Call after the shown project changed in any way.
    fn changed(&mut self) {
        if self.project().floor(self.floor).is_none() {
            self.floor = self.project().floors[0].id;
        }
        self.layout = Rc::new(Layout::of(self.floor()));
        let kinds = self.project().kinds();
        let mut selection = std::mem::take(&mut self.selection);
        selection.retain(|id| kinds.contains_key(id));
        self.select(selection);
        self.stamp += 1;
    }

    pub fn selection(&self) -> &[Id] {
        &self.selection
    }

    pub fn is_selected(&self, id: Id) -> bool {
        self.selection.contains(&id)
    }

    /// What is selected, if it is one thing.
    pub fn selected(&self) -> Option<Id> {
        match self.selection[..] {
            [id] => Some(id),
            _ => None,
        }
    }

    /// Selects these instead of what was selected, and tells the CLI.
    pub fn select(&mut self, ids: impl IntoIterator<Item = Id>) {
        self.selection = ids.into_iter().collect();
        if self.published.as_ref() != Some(&self.selection) {
            // Editing goes on without it, such as when the file is read-only.
            let _ = self.store.publish_selection(&self.selection);
            self.published = Some(self.selection.clone());
        }
    }

    /// Adds something to the selection, or takes it out again.
    pub fn toggle(&mut self, id: Id) {
        let mut ids = self.selection.clone();
        match ids.iter().position(|i| *i == id) {
            Some(i) => drop(ids.remove(i)),
            None => ids.push(id),
        }
        self.select(ids);
    }

    fn selected_items(&self) -> Vec<Item> {
        let floor = self.floor();
        self.selection.iter().filter_map(|id| floor.item(*id)).cloned().collect()
    }

    pub fn set_floor(&mut self, id: Id) {
        self.cancel();
        self.floor = id;
        self.select([]);
        self.changed();
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.cancel();
        self.tool = tool;
        if self.tool != Tool::Select {
            self.select([]);
        }
    }

    /// Starts placing a model, which joins the project together with the item.
    /// Its geometry has to be in the project file already.
    pub fn place(&mut self, model: Model) {
        self.set_tool(Tool::Place(model.key.clone()));
        self.bringing = Some(model);
    }

    /// Whether the model with this geometry is being placed for the first time.
    pub fn is_bringing(&self, asset: &str) -> bool {
        let Some(m) = &self.bringing else { return false };
        m.asset == asset && self.tool == Tool::Place(m.key.clone())
    }

    /// Drops whatever is in progress. Returns whether there was anything.
    pub fn cancel(&mut self) -> bool {
        let busy = self.start.is_some() || self.press.is_some();
        self.start = None;
        self.end = None;
        self.press = None;
        self.typed.clear();
        self.snap = None;
        self.problem = None;
        self.clear_preview();
        busy
    }

    /// Escape: first stop drawing, then put the tool down, then deselect.
    pub fn escape(&mut self) {
        if !self.cancel() {
            if self.tool != Tool::Select {
                self.tool = Tool::Select;
            } else {
                self.select([]);
            }
        }
    }

    fn clear_preview(&mut self) {
        self.pending.clear();
        if self.preview.take().is_some() {
            self.changed();
        }
    }

    /// Shows an edit without saving it. An impossible edit leaves the last
    /// possible one on screen and explains itself in `problem`.
    fn propose(&mut self, commands: Vec<Command>) {
        if commands == self.pending && self.preview.is_some() {
            return;
        }
        let mut next = self.store.project().clone();
        match next.apply(&commands) {
            Ok(_) => {
                self.problem = None;
                self.pending = commands;
                self.preview = Some(next);
                self.changed();
            }
            Err(e) => self.problem = Some(e.to_string()),
        }
    }

    /// Saves the edit being shown.
    fn accept(&mut self) -> Vec<Id> {
        let commands = std::mem::take(&mut self.pending);
        self.commit(commands)
    }

    /// Applies and saves commands. Returns the ids they created.
    pub fn commit(&mut self, commands: Vec<Command>) -> Vec<Id> {
        self.pending.clear();
        self.preview = None;
        let result = self.store.apply(&commands);
        self.changed();
        match result {
            Ok(ids) => {
                self.problem = None;
                ids
            }
            Err(e) => {
                self.problem = Some(e.to_string());
                Vec::new()
            }
        }
    }

    /// Runs something else on the store, such as undo or restoring a version.
    pub fn with_store<T>(
        &mut self,
        f: impl FnOnce(&mut Store) -> roomio_store::Result<T>,
    ) -> Option<T> {
        self.cancel();
        let result = f(&mut self.store);
        self.changed();
        result.map_err(|e| self.problem = Some(e.to_string())).ok()
    }

    /// Picks up edits made elsewhere. Returns whether there were any.
    pub fn refresh(&mut self) -> bool {
        // Mid-drag the edit is based on what is on screen; wait for the end.
        if self.press.is_some() {
            return false;
        }
        match self.store.refresh() {
            Ok(true) => {
                self.clear_preview();
                self.changed();
                true
            }
            _ => false,
        }
    }

    /// Fits the floor, or a comfortable empty area, into the window.
    pub fn zoom_to_fit(&mut self) {
        let floor = self.floor();
        let points = floor
            .walls
            .iter()
            .flat_map(|w| [w.a, w.b])
            .chain(floor.items.iter().flat_map(Item::footprint))
            .chain(floor.underlay.iter().flat_map(|u| {
                let [w, h] = u.pixels.map(|v| v as f64 * u.mm_per_px);
                [u.at, u.at + pt(w, h)]
            }));
        let (lo, hi) = geom::bounds(points).unwrap_or((pt(0.0, 0.0), pt(8000.0, 6000.0)));
        let extent = hi - lo;
        self.view.center = lo.lerp(hi, 0.5);
        let fit =
            (self.view.size.x / (extent.x + 1600.0)).min(self.view.size.y / (extent.y + 1600.0));
        self.view.scale = fit.clamp(0.004, 0.5);
    }

    pub fn resize(&mut self, size: Pt) {
        self.view.size = size;
    }

    fn grid_step(&self) -> f64 {
        if self.grid { self.project().units.grid_step() } else { 0.0 }
    }

    fn snap_options(&self, ignore: Vec<Pt>) -> SnapOptions {
        SnapOptions {
            reach: GRAB / self.view.scale,
            grid: self.grid_step(),
            from: self.start,
            ignore,
        }
    }

    pub fn pointer_down(&mut self, screen: Pt, hold: Hold) {
        let pan = hold == Hold::Look;
        let plan = self.view.to_plan(screen);
        self.pointer = plan;
        self.problem = None;
        let drag = if pan {
            Drag::Pan
        } else if self.tool == Tool::Select {
            self.grab(plan, hold)
        } else {
            self.hover(plan);
            Drag::Draw
        };
        self.press = Some(Press { screen, plan, last: screen, moved: false, drag });
        if !pan && self.tool == Tool::Scale && self.end.take().is_some() {
            self.start = None;
            self.hover(plan);
        }
        let draws = matches!(self.tool, Tool::Room | Tool::Wall | Tool::Patch | Tool::Scale);
        if !pan && draws && self.start.is_none() {
            self.start = self.snap.as_ref().map(|s| s.at);
        }
    }

    pub fn pointer_move(&mut self, screen: Pt) {
        let plan = self.view.to_plan(screen);
        self.pointer = plan;
        let Some(press) = &mut self.press else {
            self.hover(plan);
            return;
        };
        press.moved |= press.screen.dist(screen) > CLICK;
        if !press.moved {
            return;
        }
        let by = screen - std::mem::replace(&mut press.last, screen);
        let (drag, begin) = (press.drag.clone(), press.plan);
        match drag {
            Drag::Pan | Drag::Pick { .. } => self.view.pan(by),
            drag => self.drag(&drag, begin, plan),
        }
    }

    pub fn pointer_up(&mut self, screen: Pt) {
        let Some(press) = self.press.take() else { return };
        let plan = self.view.to_plan(screen);
        match press.drag {
            Drag::Pan => {
                // A click on empty paper.
                if !press.moved && self.tool == Tool::Select {
                    self.select([]);
                }
            }
            // A click on one of several picks just that one.
            Drag::Pick { id } | Drag::Item { id, .. } if !press.moved => self.select([id]),
            Drag::Pick { .. } => {}
            Drag::Draw => self.draw(plan, press.moved),
            _ if press.moved => {
                self.accept();
                self.snap = None;
            }
            _ => {}
        }
    }

    /// What a click in plan coordinates would select.
    pub fn hit(&self, p: Pt) -> Option<Id> {
        let reach = GRAB / self.view.scale;
        let floor = self.floor();
        let here = || floor.items.iter().rev().filter(|i| geom::contains(&i.footprint(), p));
        // What hangs is above everything else.
        if let Some(item) = here().find(|i| self.project().hangs(i)).or_else(|| here().next()) {
            return Some(item.id);
        }
        let on_wall = |w: &Wall| {
            geom::closest_on_segment(p, w.a, w.b).dist(p) <= (w.thickness / 2.0).max(reach * 0.7)
        };
        let opening = floor.openings.iter().find(|o| {
            floor.wall(o.wall).is_some_and(|w| {
                on_wall(w) && ((p - w.a).dot(w.dir()) - o.offset).abs() <= o.width / 2.0
            })
        });
        opening
            .map(|o| o.id)
            .or_else(|| floor.walls.iter().find(|w| on_wall(w)).map(|w| w.id))
            .or_else(|| {
                let room = floor.room(self.layout.room_at(p)?.id)?;
                let patch = room.patches.iter().rev().find(|x| geom::contains(&x.outline, p));
                Some(patch.map_or(room.id, |x| x.id))
            })
    }

    /// Centre of the rotation handle of the selected item, on the plan.
    pub fn handle(&self, item: &Item) -> Pt {
        let out = item.size[1] / 2.0 + HANDLE / self.view.scale;
        item.at + pt(0.0, out).rotated(item.rotation)
    }

    fn grab(&mut self, p: Pt, hold: Hold) -> Drag {
        if hold == Hold::Add {
            if let Some(id) = self.hit(p) {
                self.toggle(id);
            }
            return Drag::Draw;
        }
        if hold != Hold::Move {
            return self.hit(p).map_or(Drag::Pan, |id| Drag::Pick { id });
        }
        let reach = GRAB / self.view.scale;
        let floor = self.floor();
        // Handles of the current selection come before anything under them.
        if let Some(id) = self.selected() {
            if let Some(item) = floor.item(id)
                && self.handle(item).dist(p) <= reach
            {
                return Drag::Turn { id };
            }
            if let Some(w) = floor.wall(id)
                && let Some(from) = [w.a, w.b].into_iter().find(|e| e.dist(p) <= reach)
            {
                return Drag::Corner { from };
            }
        }
        let Some(id) = self.hit(p) else { return Drag::Pan };
        let drag = if let Some(i) = floor.item(id) {
            Drag::Item { id, grab: p - i.at }
        } else if let Some(o) = floor.opening(id) {
            let along = floor.wall(o.wall).map_or(0.0, |w| (p - w.a).dot(w.dir()));
            Drag::Opening { id, grab: along - o.offset }
        } else if floor.wall(id).is_some() {
            Drag::Wall { id }
        } else if self.selected() == Some(id) && floor.room(id).is_some() {
            Drag::Room { id }
        } else {
            // Rooms cover most of the plan: only a selected room can be
            // dragged, as one easily misses something in it.
            return Drag::Pick { id };
        };
        // Furniture that is selected together moves together.
        if !(self.is_selected(id) && matches!(drag, Drag::Item { .. })) {
            self.select([id]);
        }
        drag
    }

    fn drag(&mut self, drag: &Drag, begin: Pt, p: Pt) {
        // Everything is measured against the saved state, not the preview.
        let saved = self.store.project().floor(self.floor).cloned();
        let Some(floor) = saved else { return };
        let reach = GRAB / self.view.scale;
        let command = match *drag {
            Drag::Pan | Drag::Pick { .. } => return,
            Drag::Draw if self.tool == Tool::Select => {
                // Nothing to draw: look around.
                let by = self.view.to_screen(p) - self.view.to_screen(begin);
                self.view.pan(by);
                return;
            }
            Drag::Draw => return self.hover(p),
            Drag::Item { id, grab } => {
                let Some(item) = floor.item(id) else { return };
                let wanted = p - grab;
                let (near, _) = match self.project().hangs(item) {
                    true => (snap_middle(&self.layout, wanted, reach), 0.0),
                    false => {
                        snap_item(&self.layout, wanted, item.size, item.rotation, reach, false)
                    }
                };
                let step = self.grid_step() / 2.0;
                let round = |near: f64, v: f64| {
                    if near != geom::tidy(v) || step == 0.0 {
                        near
                    } else {
                        (v / step).round() * step
                    }
                };
                let at = pt(round(near.x, wanted.x), round(near.y, wanted.y));
                let by = at - item.at;
                let others = self.selection.iter().filter(|i| **i != id);
                let others = others.filter_map(|i| floor.item(*i));
                let mut commands = vec![update_item(id, Some(at), None)];
                commands.extend(others.map(|i| update_item(i.id, Some(i.at + by), None)));
                return self.propose(commands);
            }
            Drag::Turn { id } => {
                let Some(item) = floor.item(id) else { return };
                let v = p - item.at;
                let angle = (-v.x).atan2(v.y).to_degrees();
                let step = (angle / 15.0).round() * 15.0;
                let angle = if (angle - step).abs() < 4.0 { step } else { angle.round() };
                update_item(id, None, Some(angle))
            }
            Drag::Opening { id, grab } => {
                let Some(o) = floor.opening(id) else { return };
                // Follow the pointer to another wall, but hold on to this one a bit.
                let gap = |w: &Wall| geom::closest_on_segment(p, w.a, w.b).dist(p);
                let wall = floor.walls.iter().filter(|w| w.len() > o.width).min_by(|a, b| {
                    let score = |w: &Wall| gap(w) - if w.id == o.wall { 3.0 * reach } else { 0.0 };
                    score(a).total_cmp(&score(b))
                });
                let Some(wall) = wall else { return };
                let along = (p - wall.a).dot(wall.dir());
                let grab = if wall.id == o.wall { grab } else { 0.0 };
                Command::UpdateOpening {
                    id,
                    wall: Some(wall.id),
                    offset: Some(self.slide(wall, along - grab, o.width)),
                    width: None,
                    height: None,
                    sill: None,
                    flip_hinge: None,
                    flip_side: None,
                    closed: None,
                    frame: None,
                    leaf: None,
                    strip: None,
                }
            }
            Drag::Wall { id } => {
                let Some(w) = floor.wall(id) else { return };
                // Walls move sideways only; sliding along makes no sense.
                let n = w.dir().perp();
                let target = w.a + n * (p - begin).dot(n);
                let s = snap_point(&floor, target, &self.snap_options(vec![w.a, w.b]));
                let by = n * (s.at - w.a).dot(n);
                Command::MoveWall { id, by }
            }
            Drag::Corner { from } => {
                let others = floor.walls.iter().filter_map(|w| {
                    if w.a.near(from) { Some(w.b) } else { w.b.near(from).then_some(w.a) }
                });
                let mut options = self.snap_options(vec![from]);
                options.from = others.min_by(|a, b| {
                    let off = |q: &Pt| (q.x - p.x).abs().min((q.y - p.y).abs());
                    off(a).total_cmp(&off(b))
                });
                let s = snap_point(&floor, p, &options);
                let to = s.at;
                self.snap = Some(s);
                Command::MoveCorner { floor: Some(floor.id), from, to }
            }
            Drag::Room { id } => {
                let step = self.grid_step();
                let round = |v: f64| if step > 0.0 { (v / step).round() * step } else { v };
                let by = p - begin;
                Command::MoveRoom { id, by: pt(round(by.x), round(by.y)) }
            }
        };
        self.propose(vec![command]);
    }

    /// A tidy position along a wall for something `width` wide.
    fn slide(&self, wall: &Wall, along: f64, width: f64) -> f64 {
        let reach = GRAB / self.view.scale;
        let middle = wall.len() / 2.0;
        let margin = width / 2.0 + 20.0;
        let step = self.grid_step() / 2.0;
        let along = if (along - middle).abs() < reach {
            middle
        } else if step > 0.0 {
            (along / step).round() * step
        } else {
            along
        };
        along.clamp(margin, (wall.len() - margin).max(margin))
    }

    /// Shows what a click would do with the current tool.
    fn hover(&mut self, p: Pt) {
        match self.tool.clone() {
            Tool::Select => {}
            Tool::Room | Tool::Wall => {
                let snapped = {
                    // The wall being previewed must not attract its own end.
                    let saved = self.store.project().floor(self.floor);
                    saved.map(|f| snap_point(f, p, &self.snap_options(Vec::new())))
                };
                self.snap = snapped;
                self.propose_drawing();
            }
            Tool::Patch => {
                let at = self.snap_to_room(p);
                self.snap = Some(Snapped { at, guides: Vec::new(), on_corner: false });
                self.propose_drawing();
            }
            Tool::Scale => {
                // Snapping would get in the way of hitting a drawn line.
                let at = self.end.unwrap_or(p);
                self.snap = Some(Snapped { at, guides: Vec::new(), on_corner: false });
            }
            Tool::Opening(kind) => {
                let reach = 3.0 * GRAB / self.view.scale;
                let Some(floor) = self.store.project().floor(self.floor) else { return };
                let near = floor
                    .walls
                    .iter()
                    .map(|w| (w, geom::closest_on_segment(p, w.a, w.b).dist(p)))
                    .filter(|(w, d)| *d < w.thickness / 2.0 + reach)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                let Some((wall, _)) = near else {
                    self.clear_preview();
                    self.problem = None;
                    return;
                };
                let width = match kind {
                    OpeningKind::Door => 900.0,
                    OpeningKind::Window => 1200.0,
                    OpeningKind::Opening => 1000.0,
                };
                let offset = self.slide(wall, (p - wall.a).dot(wall.dir()), width);
                let command = Command::AddOpening {
                    wall: wall.id,
                    kind,
                    offset: Some(offset),
                    width: None,
                    height: None,
                    sill: None,
                };
                // Nothing to click on where it does not fit.
                self.clear_preview();
                self.propose(vec![command]);
            }
            Tool::Place(model) => {
                // The project on screen has it as soon as it is previewed.
                let saved = self.store.project().model(&model);
                let new = self.bringing.clone().filter(|m| saved.is_none() && m.key == model);
                let Some(m) = saved.or(new.as_ref()) else { return };
                let reach = GRAB / self.view.scale;
                let (at, rotation) = match m.hangs {
                    true => (snap_middle(&self.layout, p, 2.0 * reach), 0.0),
                    false => snap_item(&self.layout, p, m.size, 0.0, 2.0 * reach, true),
                };
                let add = Command::AddItem {
                    floor: Some(self.floor),
                    model,
                    at,
                    rotation,
                    flipped: false,
                    size: None,
                    elevation: 0.0,
                    name: None,
                    material: None,
                    light: None,
                };
                let bring = new.map(|model| Command::AddModel { model });
                self.propose(bring.into_iter().chain([add]).collect());
            }
        }
    }

    /// Lines a point up with the surfaces of the walls around it, or the grid.
    fn snap_to_room(&self, p: Pt) -> Pt {
        let reach = GRAB / self.view.scale;
        let step = self.grid_step();
        let corners: Vec<Pt> = self.layout.rooms.iter().flat_map(|r| r.outline.clone()).collect();
        let snap = |v: f64, axis: fn(&Pt) -> f64| {
            let near = corners.iter().map(axis).filter(|c| (c - v).abs() <= reach);
            let grid = if step > 0.0 { (v / step).round() * step } else { v };
            near.min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(grid)
        };
        pt(snap(p.x, |c| c.x), snap(p.y, |c| c.y))
    }

    /// Previews the wall, room or patch between `start` and the pointer.
    fn propose_drawing(&mut self) {
        let (Some(from), Some(s)) = (self.start, self.snap.clone()) else { return };
        let Some(to) = self.typed_end(from, s.at).or(Some(s.at)) else { return };
        match self.drawing(from, to) {
            Some(command) => self.propose(vec![command]),
            None => self.clear_preview(),
        }
    }

    fn drawing(&self, from: Pt, to: Pt) -> Option<Command> {
        let v = to - from;
        match self.tool {
            Tool::Wall if v.len() >= 50.0 => Some(Command::AddWall {
                floor: Some(self.floor),
                a: from,
                b: to,
                thickness: None,
                height: None,
            }),
            Tool::Room if v.x.abs() >= 300.0 && v.y.abs() >= 300.0 => Some(Command::AddRoom {
                floor: Some(self.floor),
                points: vec![from, pt(to.x, from.y), to, pt(from.x, to.y)],
                inside: false,
                name: None,
                thickness: None,
            }),
            Tool::Patch if v.x.abs() >= 50.0 && v.y.abs() >= 50.0 => {
                let room = self.layout.room_at(from.lerp(to, 0.5))?.id;
                let own = &self.floor().room(room)?.floor_material;
                // Something that shows, until another material is picked.
                let material = if own == "tile" { "oak" } else { "tile" }.into();
                let outline = vec![from, pt(to.x, from.y), to, pt(from.x, to.y)];
                Some(Command::AddPatch { room, outline, material })
            }
            _ => None,
        }
    }

    /// Where the drawing ends according to typed measurements: one length for
    /// a wall, inside width and depth for a room or patch.
    fn typed_end(&self, from: Pt, toward: Pt) -> Option<Pt> {
        let units = self.project().units;
        let v = toward - from;
        if self.tool == Tool::Wall {
            let length = units.parse_length(&self.typed).ok()?;
            let dir = if v.len() > 1.0 { v.unit() } else { pt(1.0, 0.0) };
            return Some(from + dir * length);
        }
        let (w, d) = self.typed.split_once(['x', ',', '*'])?;
        let (w, d) = (units.parse_length(w).ok()?, units.parse_length(d).ok()?);
        let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
        let walls = if self.tool == Tool::Room { WALL_THICKNESS } else { 0.0 };
        let (w, d) = (w + walls, d + walls);
        Some(from + pt(sign(v.x) * w, sign(v.y) * d))
    }

    /// A character typed on the plan. Returns whether it was used.
    pub fn type_char(&mut self, c: char) -> bool {
        let measures = matches!(self.tool, Tool::Room | Tool::Wall | Tool::Patch | Tool::Scale);
        if self.start.is_none() || !measures {
            return false;
        }
        let wanted = c.is_ascii_digit()
            || ".,'\"".contains(c)
            || (!self.typed.is_empty() && "xmcinft* ".contains(c));
        if wanted && self.typed.len() < 24 {
            self.typed.push(c);
            self.propose_drawing();
        }
        wanted
    }

    pub fn backspace(&mut self) -> bool {
        let used = self.typed.pop().is_some();
        if used {
            self.propose_drawing();
        }
        used
    }

    /// Enter finishes what is being drawn.
    pub fn enter(&mut self) {
        if self.tool == Tool::Scale {
            self.finish_scale();
        } else if self.start.is_some() {
            self.propose_drawing();
            self.finish_drawing();
        }
    }

    fn draw(&mut self, p: Pt, moved: bool) {
        match self.tool {
            Tool::Select => {}
            Tool::Opening(_) => {
                if self.preview.is_some() {
                    self.accept();
                }
            }
            Tool::Place(_) => {
                let ids = self.accept();
                // One at a time: the new piece is ready to be adjusted.
                self.tool = Tool::Select;
                self.select(ids.first().copied());
            }
            Tool::Scale => {
                self.hover(p);
                let far = |a: Pt, b: Pt| a.dist(b) * self.view.scale > CLICK;
                if let (Some(a), Some(s)) = (self.start, &self.snap)
                    && far(a, s.at)
                {
                    self.end = Some(s.at);
                }
            }
            Tool::Room | Tool::Wall | Tool::Patch => {
                self.hover(p);
                // The first click only sets the start, unless it was a drag.
                let started_here =
                    self.start.zip(self.snap.as_ref()).is_some_and(|(a, s)| a.near(s.at));
                if moved || !started_here {
                    self.finish_drawing();
                }
            }
        }
    }

    /// Scales the plan image so that the marked distance has the typed length.
    fn finish_scale(&mut self) {
        let (Some(from), Some(snap)) = (self.start, &self.snap) else { return };
        let to = self.end.unwrap_or(snap.at);
        let length = match self.project().units.parse_length(&self.typed) {
            Ok(length) => length,
            Err(e) => {
                self.problem = Some(e.to_string());
                return;
            }
        };
        let floor = Some(self.floor);
        self.commit(vec![Command::CalibrateUnderlay { floor, from, to, length }]);
        if self.problem.is_none() {
            self.set_tool(Tool::Select);
            self.zoom_to_fit();
        }
    }

    fn finish_drawing(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let end = match &self.pending[0] {
            Command::AddWall { b, .. } => Some(*b),
            _ => None,
        };
        // Reaching an existing wall completes the shape; otherwise go on.
        let closes = end.is_some_and(|b| {
            self.store.project().floor(self.floor).is_some_and(|f| {
                f.walls.iter().any(|w| geom::closest_on_segment(b, w.a, w.b).near(b))
            })
        });
        let ids = self.accept();
        self.typed.clear();
        if self.problem.is_some() {
            return;
        }
        match end {
            Some(b) if !closes => self.start = Some(b),
            _ => self.start = None,
        }
        if matches!(self.tool, Tool::Room | Tool::Patch) {
            self.tool = Tool::Select;
            self.select(ids.first().copied());
        }
        self.snap = None;
    }

    pub fn delete_selection(&mut self) {
        if !self.selection.is_empty() {
            self.commit(vec![Command::Remove { ids: self.selection.clone() }]);
        }
    }

    /// Arrow keys: moves the selected items, or a room or wall, by one step.
    pub fn nudge(&mut self, direction: Pt, fine: bool) {
        let by = direction * if fine { 10.0 } else { self.project().units.grid_step() };
        let items = self.selected_items();
        if !items.is_empty() {
            self.commit(items.iter().map(|i| update_item(i.id, Some(i.at + by), None)).collect());
            return;
        }
        // Rooms share walls, which would move twice.
        let Some(id) = self.selected() else { return };
        let command = match () {
            () if self.floor().room(id).is_some() => Command::MoveRoom { id, by },
            () if self.floor().wall(id).is_some() => Command::MoveWall { id, by },
            () => return,
        };
        self.commit(vec![command]);
    }

    /// Turns the selected items by a quarter, around their common middle.
    pub fn turn_selection(&mut self) {
        let items = self.selected_items();
        let Some((low, high)) = geom::bounds(items.iter().flat_map(Item::footprint)) else {
            return;
        };
        let middle = low.lerp(high, 0.5);
        let turned = |i: &Item| {
            let at = (items.len() > 1).then(|| middle + (i.at - middle).rotated(90.0));
            update_item(i.id, at, Some(i.rotation + 90.0))
        };
        self.commit(items.iter().map(turned).collect());
    }

    /// Swaps left and right of the selected items. Several become the mirror
    /// image of the whole group, as seen on the plan.
    pub fn flip_selection(&mut self) {
        let items = self.selected_items();
        let Some((low, high)) = geom::bounds(items.iter().flat_map(Item::footprint)) else {
            return;
        };
        let group = items.len() > 1;
        let flip = |i: &Item| Command::UpdateItem {
            id: i.id,
            at: group.then(|| pt(low.x + high.x - i.at.x, i.at.y)),
            rotation: group.then_some(-i.rotation),
            flipped: Some(!i.flipped),
            size: None,
            elevation: None,
            name: None,
            material: None,
            light: None,
        };
        self.commit(items.iter().map(flip).collect());
    }

    /// Places copies of the selected items next to them.
    pub fn duplicate_selection(&mut self) {
        let items = self.selected_items();
        let Some((low, high)) = geom::bounds(items.iter().flat_map(Item::footprint)) else {
            return;
        };
        let by = match &items[..] {
            [one] => pt(one.size[0] + 100.0, 0.0).rotated(one.rotation),
            _ => pt(high.x - low.x + 100.0, 0.0),
        };
        let copies = items.into_iter().map(|i| Command::AddItem {
            floor: Some(self.floor),
            at: i.at + by,
            model: i.model,
            rotation: i.rotation,
            flipped: i.flipped,
            size: Some(i.size),
            elevation: i.elevation,
            name: Some(i.name),
            material: i.material,
            light: i.light,
        });
        let ids = self.commit(copies.collect());
        self.select(ids);
    }

    /// Gives all selected items another material; "" is their own again.
    pub fn set_material(&mut self, key: &str) {
        let change = |i: &Item| Command::UpdateItem {
            id: i.id,
            at: None,
            rotation: None,
            flipped: None,
            size: None,
            elevation: None,
            name: None,
            material: Some(key.into()),
            light: None,
        };
        self.commit(self.selected_items().iter().map(change).collect());
    }
}

/// Lamps often hang in the middle of a room.
fn snap_middle(layout: &Layout, p: Pt, reach: f64) -> Pt {
    let middle = layout.room_at(p).map(|r| r.center);
    middle.filter(|m| m.dist(p) <= reach).unwrap_or(p)
}

fn update_item(id: Id, at: Option<Pt>, rotation: Option<f64>) -> Command {
    Command::UpdateItem {
        id,
        at,
        rotation,
        flipped: None,
        size: None,
        elevation: None,
        name: None,
        material: None,
        light: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Desk {
        _dir: tempfile::TempDir,
        e: Editor,
    }

    /// An editor where one pixel is 10 mm and the origin is at (400, 300).
    fn desk() -> Desk {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::create(dir.path().join("t.roomio"), Project::new("Test")).unwrap();
        Desk { _dir: dir, e: Editor::new(store) }
    }

    impl Desk {
        fn px(&self, x: f64, y: f64) -> Pt {
            self.e.view.to_screen(pt(x, y))
        }
        fn click(&mut self, x: f64, y: f64) {
            let s = self.px(x, y);
            self.e.pointer_move(s);
            self.e.pointer_down(s, Hold::Nothing);
            self.e.pointer_up(s);
        }
        fn drag(&mut self, a: (f64, f64), b: (f64, f64)) {
            self.drag_with(Hold::Move, a, b);
        }
        fn drag_with(&mut self, hold: Hold, a: (f64, f64), b: (f64, f64)) {
            let (a, b) = (self.px(a.0, a.1), self.px(b.0, b.1));
            self.e.pointer_move(a);
            self.e.pointer_down(a, hold);
            for i in 1..=4 {
                self.e.pointer_move(a.lerp(b, i as f64 / 4.0));
            }
            self.e.pointer_up(b);
        }
        fn room(&mut self) {
            self.e.set_tool(Tool::Room);
            self.drag((0., 0.), (4000., 3000.));
        }
        fn floor(&self) -> &Floor {
            self.e.floor()
        }
    }

    #[test]
    fn a_room_can_be_dragged_or_clicked_out() {
        let mut d = desk();
        d.room();
        assert_eq!(d.floor().rooms.len(), 1);
        assert_eq!(d.e.tool, Tool::Select);
        assert_eq!(d.e.selected(), Some(d.floor().rooms[0].id));
        d.e.set_tool(Tool::Room);
        d.click(4020., 30.);
        assert_eq!(d.floor().rooms.len(), 1);
        d.click(7000., 3000.);
        assert_eq!((d.floor().rooms.len(), d.floor().walls.len()), (2, 7));
    }

    #[test]
    fn typed_sizes_are_exact_inside_sizes() {
        let mut d = desk();
        d.e.set_tool(Tool::Room);
        d.click(0., 0.);
        "412x3.05m".chars().for_each(|c| assert!(d.e.type_char(c)));
        d.e.enter();
        assert_eq!(d.e.layout().rooms[0].extent(), pt(4120., 3050.));
    }

    #[test]
    fn walls_chain_until_they_close() {
        let mut d = desk();
        d.e.set_tool(Tool::Wall);
        d.click(0., 0.);
        d.click(3000., 20.);
        d.click(3000., 2000.);
        d.e.type_char('3');
        d.e.type_char('m');
        d.e.pointer_move(d.px(1000., 2010.));
        d.e.enter();
        assert!(d.e.start.is_some());
        d.click(0., 0.);
        assert!(d.e.start.is_none());
        assert_eq!((d.floor().walls.len(), d.floor().rooms.len()), (4, 1));
        assert_eq!(d.e.store.history(false, 99).unwrap().len(), 5);
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut d = desk();
        d.room();
        let before = d.e.store.revision();
        d.drag((4000., 1500.), (5010., 1700.));
        assert_eq!(d.e.store.revision(), before + 1);
        assert_eq!(d.e.layout().rooms[0].extent().x, 4880.);
        d.e.with_store(Store::undo);
        assert_eq!(d.e.layout().rooms[0].extent().x, 3880.);
    }

    #[test]
    fn corners_can_be_pulled_once_a_wall_is_selected() {
        let mut d = desk();
        d.room();
        d.click(2000., 0.);
        d.drag((4000., 0.), (5000., -1000.));
        assert!(d.floor().walls.iter().any(|w| w.a == pt(5000., -1000.)));
        assert_eq!(d.floor().rooms.len(), 1);
    }

    #[test]
    fn doors_preview_on_walls_and_slide_to_others() {
        let mut d = desk();
        d.room();
        d.e.set_tool(Tool::Opening(OpeningKind::Door));
        d.e.pointer_move(d.px(1000., 60.));
        assert_eq!(d.floor().openings.len(), 1);
        assert!(d.e.store.project().floors[0].openings.is_empty());
        d.e.pointer_move(d.px(2000., 1500.));
        assert!(d.floor().openings.is_empty());
        d.click(1000., 60.);
        d.e.set_tool(Tool::Select);
        let first = d.floor().openings[0].wall;
        d.drag((1000., 0.), (4000., 1440.));
        let o = &d.floor().openings[0];
        assert_ne!(o.wall, first);
        // Wall centre is a magnet.
        assert_eq!(o.offset, 1500.);
    }

    #[test]
    fn furniture_places_moves_and_turns() {
        let mut d = desk();
        d.room();
        d.e.set_tool(Tool::Place("sofa".into()));
        d.click(2000., 300.);
        let i = d.floor().items[0].clone();
        assert_eq!((i.at, i.rotation), (pt(2000., 510.), 0.));
        assert_eq!(d.e.selected(), Some(i.id));
        d.drag((2000., 510.), (2000., 1700.));
        let handle = d.e.handle(&d.floor().items[0]);
        d.drag((handle.x, handle.y), (500., 1710.));
        assert_eq!(d.floor().items[0].rotation, 90.);
        d.e.flip_selection();
        let i = &d.floor().items[0];
        assert!(i.flipped && i.rotation == 90., "it stays where it is");
        d.e.duplicate_selection();
        assert_eq!(d.floor().items.len(), 2);
        assert!(d.floor().items[1].flipped);
        d.e.delete_selection();
        assert_eq!(d.floor().items.len(), 1);
    }

    #[test]
    fn several_pieces_are_picked_and_changed_together() {
        let mut d = desk();
        let table = |x: f64| {
            let add = serde_json::json!({"op": "add_item", "model": "table", "at": [x, 0.0]});
            serde_json::from_value::<Command>(add).unwrap()
        };
        let ids = d.e.commit(vec![table(0.0), table(3000.0), table(6000.0)]);
        let add = |d: &mut Desk, x: f64, y: f64| {
            let s = d.px(x, y);
            d.e.pointer_down(s, Hold::Add);
            d.e.pointer_up(s);
        };
        let other = |d: &Desk| Store::open(d.e.store.path()).unwrap().selection().unwrap();
        d.click(0., 0.);
        add(&mut d, 3000., 0.);
        add(&mut d, 6000., 0.);
        add(&mut d, 3000., 0.);
        add(&mut d, 0., 5000.); // nothing there
        assert_eq!(d.e.selection(), [ids[0], ids[2]]);
        assert_eq!(other(&d), Some(vec![ids[0], ids[2]]), "others can see it");

        let at = |d: &Desk| d.floor().items.iter().map(|i| i.at).collect::<Vec<_>>();
        let before = d.e.store.revision();
        d.drag((0., 0.), (0., 2000.));
        assert_eq!(at(&d), [pt(0., 2000.), pt(3000., 0.), pt(6000., 2000.)]);
        assert_eq!(d.e.store.revision(), before + 1, "one undo step");
        d.e.turn_selection();
        assert_eq!(at(&d), [pt(3000., -1000.), pt(3000., 0.), pt(3000., 5000.)]);
        d.e.flip_selection();
        assert_eq!(at(&d), [pt(3000., -1000.), pt(3000., 0.), pt(3000., 5000.)]);
        assert_eq!(d.floor().items[0].rotation, 270., "mirrored as a group");
        d.e.with_store(Store::undo);
        d.e.with_store(Store::undo);
        d.e.nudge(pt(0., -1.), true);
        assert_eq!(at(&d)[2], pt(6000., 1990.));
        d.e.set_material("steel");
        let steel = d.floor().items.iter().filter(|i| i.material.is_some()).count();
        assert_eq!(steel, 2);
        d.e.duplicate_selection();
        assert_eq!((d.floor().items.len(), d.e.selection().len()), (5, 2));
        d.e.delete_selection();
        assert_eq!((d.floor().items.len(), d.e.selection().len()), (3, 0));

        // A plain click is for one thing again.
        d.click(3000., 0.);
        add(&mut d, 0., 1990.);
        d.click(3000., 0.);
        assert_eq!(d.e.selected(), Some(ids[1]));
        let path = d.e.store.path().to_path_buf();
        drop(d.e);
        assert_eq!(Store::open(path).unwrap().selection().unwrap(), None);
    }

    #[test]
    fn dragging_an_unselected_room_looks_around() {
        let mut d = desk();
        d.room();
        d.e.select([]);
        let (before, center) = (d.e.store.revision(), d.e.view.center);
        d.drag((2000., 1500.), (2500., 1500.));
        assert_eq!(d.e.store.revision(), before);
        assert!((d.e.view.center.x - (center.x - 500.)).abs() < 1.0, "{:?}", d.e.view.center);
    }

    #[test]
    fn nothing_moves_unless_asked_to() {
        let mut d = desk();
        d.room();
        d.e.set_tool(Tool::Place("sofa".into()));
        d.click(2000., 1500.);
        let item = d.floor().items[0].clone();
        let (room, wall) = (d.floor().rooms[0].id, d.floor().walls[0].id);
        let before = d.e.store.revision();
        for id in [item.id, room, wall] {
            d.e.select([id]);
            let handle = d.e.handle(&item);
            // The sofa, its handle, the floor, a wall and a corner.
            let spots = [(item.at.x, item.at.y), (handle.x, handle.y), (500., 2500.)];
            for spot in spots.into_iter().chain([(2000., 0.), (0., 0.)]) {
                let center = d.e.view.center;
                d.drag_with(Hold::Nothing, spot, (spot.0 + 700., spot.1 + 400.));
                assert!(d.e.view.center.dist(center) > 700., "it looks around");
                d.e.view.center = center;
                assert_eq!(d.e.selection(), [id]);
            }
        }
        assert_eq!(d.e.store.revision(), before);
    }

    #[test]
    fn escape_backs_out_step_by_step() {
        let mut d = desk();
        d.e.set_tool(Tool::Wall);
        d.click(0., 0.);
        d.e.pointer_move(d.px(2000., 0.));
        assert_eq!(d.floor().walls.len(), 1);
        d.e.escape();
        assert!(d.floor().walls.is_empty() && d.e.tool == Tool::Wall);
        d.e.escape();
        assert_eq!(d.e.tool, Tool::Select);
    }

    #[test]
    fn edits_from_outside_appear() {
        let mut d = desk();
        let mut other = Store::open(d.e.store.path()).unwrap();
        other
            .apply(&[Command::AddWall {
                floor: None,
                a: pt(0., 0.),
                b: pt(1000., 0.),
                thickness: None,
                height: None,
            }])
            .unwrap();
        assert!(d.e.refresh());
        assert_eq!(d.floor().walls.len(), 1);
    }

    #[test]
    fn a_known_distance_scales_the_plan_image() {
        let mut d = desk();
        let underlay = roomio_core::Underlay {
            asset: "x.png".into(),
            pixels: [1000, 500],
            at: pt(0.0, 0.0),
            mm_per_px: 10.0,
            opacity: 0.5,
        };
        d.e.commit(vec![Command::SetUnderlay { floor: None, underlay: Some(underlay) }]);
        d.e.set_tool(Tool::Scale);
        d.click(1000., 1000.);
        d.click(3000., 1000.);
        "4m".chars().for_each(|c| assert!(d.e.type_char(c)));
        d.e.enter();
        assert_eq!(d.e.problem, None);
        // 200 pixels are 4 m now.
        assert!((d.floor().underlay.as_ref().unwrap().mm_per_px - 20.0).abs() < 1e-6);
        assert_eq!(d.e.tool, Tool::Select);

        // A mistyped length is explained and can be corrected.
        d.e.set_tool(Tool::Scale);
        d.click(1000., 1000.);
        d.click(3000., 1000.);
        d.e.enter();
        assert!(d.e.problem.is_some());
        assert_eq!(d.e.tool, Tool::Scale);
    }

    #[test]
    fn patches_start_at_the_walls_and_take_typed_sizes() {
        let mut d = desk();
        d.e.set_tool(Tool::Room);
        d.click(0., 0.);
        d.click(4000., 3000.);
        d.e.set_tool(Tool::Patch);
        d.click(90., 30.); // near the inside corner at (60, 60)
        let s = d.px(2000., 2000.);
        d.e.pointer_move(s);
        "240x92".chars().for_each(|c| assert!(d.e.type_char(c)));
        d.e.enter();
        let patch = d.floor().rooms[0].patches[0].clone();
        assert_eq!((patch.outline[0], patch.outline[2]), (pt(60., 60.), pt(2460., 980.)));
        assert_eq!((&d.e.tool, d.e.selected()), (&Tool::Select, Some(patch.id)));
        assert_eq!(d.e.hit(pt(1000., 500.)), Some(patch.id));
        assert_eq!(d.e.hit(pt(3000., 500.)), Some(d.floor().rooms[0].id));
        d.e.delete_selection();
        assert!(d.floor().rooms[0].patches.is_empty());
    }
}
