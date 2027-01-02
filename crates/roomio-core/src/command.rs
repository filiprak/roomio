//! Every change a project can go through.
//!
//! The app, the CLI and batch scripts all build these; nothing else edits a
//! [`Project`]. In JSON a command looks like
//! `{"op": "add_wall", "a": [0, 0], "b": [4000, 0]}`.

use crate::geom::{self, EPS, Pt, pt, tidy};
use crate::layout::Layout;
use crate::model::*;
use crate::units::UnitSystem;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `floor` may always be left out to mean the ground floor. Optional fields of
/// `update_*` commands keep their value when left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    SetProject {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        units: Option<UnitSystem>,
        /// Material of outside walls.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        facade: Option<String>,
    },
    SetSun {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        azimuth: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        altitude: Option<f64>,
    },
    /// Balances the light and how pictures of it look. Strengths are factors,
    /// from 0 to 10.
    SetLighting {
        /// Sets everything; the other fields then change it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        look: Option<Look>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lamps: Option<Lamps>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lamplight: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sunlight: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skylight: Option<f64>,
        /// Brightness of the view from a window.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<f64>,
        /// Photographic stops, from -5 to 5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exposure: Option<f64>,
        /// From 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contrast: Option<f64>,
        /// How much bright things are held back, from 0 to 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highlights: Option<f64>,
        /// From -1, bluish, to 1, yellowish.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warmth: Option<f64>,
        /// From 0, black and white, to 2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saturation: Option<f64>,
    },
    /// What is outside the windows.
    SetSurroundings {
        surroundings: Surroundings,
    },
    AddFloor {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
    },
    UpdateFloor {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Floor to ceiling.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
    },
    AddWall {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        a: Pt,
        b: Pt,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thickness: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
    },
    UpdateWall {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thickness: Option<f64>,
        /// 0 makes the wall reach the ceiling again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
        /// Moves the `b` end along the wall.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<f64>,
    },
    /// Moves a wall sideways or along, taking connected walls with it.
    MoveWall {
        id: Id,
        by: Pt,
    },
    /// Moves every wall end at `from`.
    MoveCorner {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        from: Pt,
        to: Pt,
    },
    /// Cuts a wall in two so that a corner can be made there.
    SplitWall {
        id: Id,
        at: Pt,
    },
    /// Adds walls around `points`, sharing any that already exist.
    AddRoom {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        /// Wall centre lines, or the clear inside of the room if `inside`.
        points: Vec<Pt>,
        #[serde(default)]
        inside: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thickness: Option<f64>,
    },
    UpdateRoom {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor_material: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wall_material: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ceiling_material: Option<String>,
    },
    /// Gives part of a room's floor another surface.
    AddPatch {
        room: Id,
        /// Corners in order. What reaches into the walls is cut off.
        outline: Vec<Pt>,
        material: String,
    },
    UpdatePatch {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<Vec<Pt>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        material: Option<String>,
    },
    /// Sets the inside size by moving the right and bottom walls.
    ResizeRoom {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<f64>,
    },
    /// Moves a room with its walls and everything in it.
    MoveRoom {
        id: Id,
        by: Pt,
    },
    AddOpening {
        wall: Id,
        kind: OpeningKind,
        /// Distance of the centre from the wall's `a` end; the middle if left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sill: Option<f64>,
    },
    UpdateOpening {
        id: Id,
        /// Moves it to another wall on the same floor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wall: Option<Id>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sill: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip_hinge: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flip_side: Option<bool>,
        /// Doors only: shuts the door, or opens it with `false`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        closed: Option<bool>,
        /// Material of the frame; "" is the standard one again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<String>,
        /// Doors only: material of the leaf; "" is the standard one again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        leaf: Option<String>,
        /// Doors only: material of a strip beside the handle; "" removes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strip: Option<String>,
    },
    AddItem {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        model: String,
        at: Pt,
        #[serde(default)]
        rotation: f64,
        /// Swaps left and right of the model.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flipped: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[f64; 3]>,
        #[serde(default)]
        elevation: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        material: Option<String>,
        /// Brightness in lumens, if not that of the model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        light: Option<f64>,
    },
    UpdateItem {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Pt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<f64>,
        /// Whether left and right of the model are swapped.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flipped: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<[f64; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        elevation: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Empty restores the model's own materials.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        material: Option<String>,
        /// Brightness in lumens; 0 switches a lamp off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        light: Option<f64>,
    },
    /// Deletes anything by id. Deleting a room deletes the walls only it uses.
    Remove {
        ids: Vec<Id>,
    },
    AddModel {
        model: Model,
    },
    RemoveModel {
        key: String,
    },
    /// Adds a material, or replaces the project's material with the same key.
    SetMaterial {
        material: Material,
    },
    RemoveMaterial {
        key: String,
    },
    /// Places an image to trace over; `underlay: null` removes it.
    SetUnderlay {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        underlay: Option<Underlay>,
    },
    /// Scales the underlay so that `from`→`to` measures `length`; `from` stays.
    CalibrateUnderlay {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor: Option<Id>,
        from: Pt,
        to: Pt,
        length: f64,
    },
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CommandError {
    #[error("there is no {what} with id {id}")]
    NotFound { what: &'static str, id: Id },
    #[error("there is no {what} called '{key}'")]
    UnknownKey { what: &'static str, key: String },
    #[error("{0}")]
    Invalid(String),
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(CommandError::Invalid(message.into()))
}

type Result<T, E = CommandError> = std::result::Result<T, E>;

pub const WALL_THICKNESS: f64 = 120.0;
/// Solid wall that has to remain beside and between openings.
const MARGIN: f64 = 20.0;
/// 10 km; anything beyond is a typo in the unit.
const MAX_COORDINATE: f64 = 1e7;

impl Command {
    /// A short description for the history list.
    pub fn describe(&self) -> String {
        match self {
            Self::SetProject { .. } => "Change project settings",
            Self::SetSun { .. } => "Move the sun",
            Self::SetLighting { .. } => "Change lighting",
            Self::SetSurroundings { .. } => "Change surroundings",
            Self::AddFloor { .. } => "Add floor",
            Self::UpdateFloor { .. } => "Change floor",
            Self::AddWall { .. } => "Draw wall",
            Self::UpdateWall { .. } => "Change wall",
            Self::MoveWall { .. } => "Move wall",
            Self::MoveCorner { .. } => "Move corner",
            Self::SplitWall { .. } => "Split wall",
            Self::AddRoom { .. } => "Draw room",
            Self::UpdateRoom { .. } => "Change room",
            Self::AddPatch { .. } => "Add floor patch",
            Self::UpdatePatch { .. } => "Change floor patch",
            Self::ResizeRoom { .. } => "Resize room",
            Self::MoveRoom { .. } => "Move room",
            Self::AddOpening { kind: OpeningKind::Door, .. } => "Add door",
            Self::AddOpening { kind: OpeningKind::Window, .. } => "Add window",
            Self::AddOpening { .. } => "Add opening",
            Self::UpdateOpening { closed: Some(true), .. } => "Close door",
            Self::UpdateOpening { closed: Some(false), .. } => "Open door",
            Self::UpdateOpening { .. } => "Change opening",
            Self::AddItem { .. } => "Place furniture",
            Self::UpdateItem { .. } => "Change furniture",
            Self::Remove { .. } => "Delete",
            Self::AddModel { .. } => "Import model",
            Self::RemoveModel { .. } => "Remove model",
            Self::SetMaterial { .. } => "Change material",
            Self::RemoveMaterial { .. } => "Remove material",
            Self::SetUnderlay { .. } => "Change plan image",
            Self::CalibrateUnderlay { .. } => "Scale plan image",
        }
        .into()
    }
}

impl Project {
    /// Applies a batch. Either all commands succeed or nothing changes.
    /// Returns the ids of everything that was created.
    pub fn apply(&mut self, commands: &[Command]) -> Result<Vec<Id>> {
        let mut next = self.clone();
        let mut created = Vec::new();
        for command in commands {
            let before: Vec<(Id, Layout)> =
                next.floors.iter().map(|f| (f.id, Layout::of(f))).collect();
            created.extend(next.step(command)?);
            next.settle(&before)?;
        }
        *self = next;
        Ok(created)
    }

    fn step(&mut self, command: &Command) -> Result<Vec<Id>> {
        use Command::*;
        match command.clone() {
            SetProject { name, units, facade } => {
                set(&mut self.name, name.map(|n| clean_name(&n)).transpose()?);
                set(&mut self.units, units);
                let facade = self.checked_material(facade)?;
                set(&mut self.facade, facade);
            }
            SetSun { azimuth, altitude } => {
                if let Some(a) = azimuth {
                    self.sun.azimuth = finite(a)?.rem_euclid(360.0);
                }
                if let Some(a) = altitude {
                    self.sun.altitude = within(a, -90.0, 90.0, "sun altitude")?;
                }
            }
            SetLighting {
                look,
                lamps,
                lamplight,
                sunlight,
                skylight,
                view,
                exposure,
                contrast,
                highlights,
                warmth,
                saturation,
            } => {
                let l = &mut self.lighting;
                set(l, look.map(Look::lighting));
                set(&mut l.lamps, lamps);
                for (now, new, low, high, what) in [
                    (&mut l.lamplight, lamplight, 0.0, 10.0, "lamplight"),
                    (&mut l.sunlight, sunlight, 0.0, 10.0, "sunlight"),
                    (&mut l.skylight, skylight, 0.0, 10.0, "skylight"),
                    (&mut l.view, view, 0.0, 10.0, "view"),
                    (&mut l.exposure, exposure, -5.0, 5.0, "exposure"),
                    (&mut l.contrast, contrast, 0.0, 1.0, "contrast"),
                    (&mut l.highlights, highlights, 0.0, 1.0, "highlights"),
                    (&mut l.warmth, warmth, -1.0, 1.0, "warmth"),
                    (&mut l.saturation, saturation, 0.0, 2.0, "saturation"),
                ] {
                    set(now, new.map(|v| within(v, low, high, what)).transpose()?);
                }
            }
            SetSurroundings { surroundings } => self.surroundings = surroundings,
            AddFloor { name, height } => {
                let name = match name {
                    Some(n) => clean_name(&n)?,
                    None => match self.floors.len() {
                        1 => "First floor".into(),
                        2 => "Second floor".into(),
                        n => format!("Floor {n}"),
                    },
                };
                let height = check_height(height.unwrap_or(Project::DEFAULT_HEIGHT))?;
                let id = self.fresh_id();
                self.floors.push(Floor::new(id, name, height));
                return Ok(vec![id]);
            }
            UpdateFloor { id, name, height } => {
                let name = name.map(|n| clean_name(&n)).transpose()?;
                let height = height.map(check_height).transpose()?;
                let floor = self
                    .floors
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or(CommandError::NotFound { what: "floor", id })?;
                set(&mut floor.name, name);
                set(&mut floor.height, height);
            }
            AddWall { floor, a, b, thickness, height } => {
                let f = self.floor_index(floor)?;
                let height = height.map(check_height).transpose()?;
                let thickness = check_thickness(thickness.unwrap_or(WALL_THICKNESS))?;
                let (a, b) = (self.join(f, point(a)?), self.join(f, point(b)?));
                if a.dist(b) < 10.0 {
                    return invalid("a wall needs to be at least 1 cm long");
                }
                return self.add_wall(f, a, b, thickness, height);
            }
            UpdateWall { id, thickness, height, length } => {
                let (f, w) = self.wall_index(id)?;
                let wall = &mut self.floors[f].walls[w];
                set(&mut wall.thickness, thickness.map(check_thickness).transpose()?);
                match height {
                    Some(0.0) => wall.height = None,
                    Some(h) => wall.height = Some(check_height(h)?),
                    None => {}
                }
                if let Some(length) = length {
                    let length = within(length, 10.0, MAX_COORDINATE, "wall length")?;
                    let (from, to) = (wall.b, wall.at(length));
                    self.move_points(f, &[from], to - from);
                }
            }
            MoveWall { id, by } => {
                let (f, w) = self.wall_index(id)?;
                let wall = self.floors[f].walls[w].clone();
                // Walls ending on this one's side move along with it.
                let mut points = vec![wall.a, wall.b];
                for other in self.floors[f].walls.iter().filter(|o| o.id != id) {
                    for end in [other.a, other.b] {
                        if geom::closest_on_segment(end, wall.a, wall.b).near(end) {
                            points.push(end);
                        }
                    }
                }
                self.move_points(f, &points, point(by)?);
            }
            MoveCorner { floor, from, to } => {
                let f = self.floor_index(floor)?;
                let (from, to) = (point(from)?, point(to)?);
                if !self.floors[f].walls.iter().any(|w| w.a.near(from) || w.b.near(from)) {
                    return invalid(format!("no wall ends at {}, {}", from.x, from.y));
                }
                self.move_points(f, &[from], to - from);
            }
            SplitWall { id, at } => {
                let (f, w) = self.wall_index(id)?;
                let wall = self.floors[f].walls[w].clone();
                let t = tidy(geom::project_on_segment(point(at)?, wall.a, wall.b));
                if t < 10.0 || t > wall.len() - 10.0 {
                    return invalid("split a wall at least 1 cm away from its ends");
                }
                let blocked = |o: &Opening| o.wall == id && (o.offset - t).abs() < o.width / 2.0;
                if self.floors[f].openings.iter().any(blocked) {
                    return invalid("there is a door or window where the wall would be split");
                }
                let new = self.fresh_id();
                let floor = &mut self.floors[f];
                let cut = wall.at(t).tidy();
                floor.walls[w].b = cut;
                floor.walls.push(Wall { id: new, a: cut, ..wall });
                for o in floor.openings.iter_mut().filter(|o| o.wall == id && o.offset > t) {
                    o.wall = new;
                    o.offset -= t;
                }
                return Ok(vec![new]);
            }
            AddRoom { floor, points, inside, name, thickness } => {
                let f = self.floor_index(floor)?;
                let name = name.map(|n| clean_name(&n)).transpose()?;
                let thickness = check_thickness(thickness.unwrap_or(WALL_THICKNESS))?;
                let mut ring = points.into_iter().map(point).collect::<Result<Vec<_>>>()?;
                ring.dedup_by(|a, b| a.near(*b));
                if ring.len() > 1 && ring[0].near(ring[ring.len() - 1]) {
                    ring.pop();
                }
                if ring.len() < 3 || geom::signed_area(&ring).abs() < 10_000.0 {
                    return invalid("a room needs at least three corners and some space inside");
                }
                if crosses_itself(&ring) {
                    return invalid("the outline of the room crosses itself");
                }
                if geom::signed_area(&ring) < 0.0 {
                    ring.reverse();
                }
                if inside {
                    ring = grow(&ring, thickness / 2.0);
                }
                let ring: Vec<Pt> = ring.into_iter().map(|p| self.join(f, p.tidy())).collect();
                let center = geom::interior_point(&ring, &[]);
                let before = Layout::of(&self.floors[f]);
                let mut created = Vec::new();
                for i in 0..ring.len() {
                    let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                    created.extend(self.add_wall(f, a, b, thickness, None)?);
                }
                self.sync_rooms(f, &before);
                let layout = Layout::of(&self.floors[f]);
                if let Some(shape) = layout.room_at(center) {
                    let id = shape.id;
                    if let (Some(room), Some(name)) =
                        (self.floors[f].rooms.iter_mut().find(|r| r.id == id), name)
                    {
                        room.name = name;
                    }
                    created.retain(|c| *c != id);
                    created.insert(0, id);
                }
                return Ok(created);
            }
            UpdateRoom { id, name, floor_material, wall_material, ceiling_material } => {
                let name = name.map(|n| clean_name(&n)).transpose()?;
                let floor_material = self.checked_material(floor_material)?;
                let wall_material = self.checked_material(wall_material)?;
                let ceiling_material = self.checked_material(ceiling_material)?;
                let (f, r) = self.room_index(id)?;
                let room = &mut self.floors[f].rooms[r];
                set(&mut room.name, name);
                set(&mut room.floor_material, floor_material);
                set(&mut room.wall_material, wall_material);
                set(&mut room.ceiling_material, ceiling_material);
            }
            AddPatch { room, outline, material } => {
                let (f, r) = self.room_index(room)?;
                let outline = self.check_patch(f, room, outline)?;
                let Some(material) = self.checked_material(Some(material))? else { unreachable!() };
                let id = self.fresh_id();
                self.floors[f].rooms[r].patches.push(Patch { id, outline, material });
                return Ok(vec![id]);
            }
            UpdatePatch { id, outline, material } => {
                let (f, r) = self.find("floor patch", id, |f| {
                    f.rooms.iter().position(|r| r.patches.iter().any(|p| p.id == id))
                })?;
                let room = self.floors[f].rooms[r].id;
                let outline = outline.map(|o| self.check_patch(f, room, o)).transpose()?;
                let material = self.checked_material(material)?;
                let patches = &mut self.floors[f].rooms[r].patches;
                if let Some(patch) = patches.iter_mut().find(|p| p.id == id) {
                    set(&mut patch.outline, outline);
                    set(&mut patch.material, material);
                }
            }
            ResizeRoom { id, width, depth } => {
                let (f, _) = self.room_index(id)?;
                for (axis, wanted) in [(pt(1.0, 0.0), width), (pt(0.0, 1.0), depth)] {
                    let Some(wanted) = wanted else { continue };
                    let wanted = within(wanted, 100.0, MAX_COORDINATE, "room size")?;
                    let layout = Layout::of(&self.floors[f]);
                    let Some(shape) = layout.room(id) else {
                        return Err(CommandError::NotFound { what: "room", id });
                    };
                    let reach = |p: Pt| p.dot(axis);
                    let edge = shape.outline.iter().copied().map(reach).fold(f64::MIN, f64::max);
                    let by = axis * (wanted - shape.extent().dot(axis));
                    let floor = &self.floors[f];
                    // Corners on the far side, give or take the wall thickness.
                    let far: Vec<Pt> = shape
                        .walls
                        .iter()
                        .filter_map(|w| floor.wall(*w))
                        .flat_map(|w| [w.a, w.b].map(|p| (p, w.thickness)))
                        .filter(|(p, t)| (reach(*p) - edge).abs() <= t / 2.0 + EPS)
                        .map(|(p, _)| p)
                        .collect();
                    self.move_points(f, &far, by);
                }
            }
            MoveRoom { id, by } => {
                let (f, r) = self.room_index(id)?;
                let by = point(by)?;
                let layout = Layout::of(&self.floors[f]);
                let Some(shape) = layout.room(id) else {
                    return Err(CommandError::NotFound { what: "room", id });
                };
                let floor = &mut self.floors[f];
                for item in floor.items.iter_mut().filter(|i| shape.contains(i.at)) {
                    item.at = (item.at + by).tidy();
                }
                floor.rooms[r].anchor = floor.rooms[r].anchor + by;
                for p in floor.rooms[r].patches.iter_mut().flat_map(|p| &mut p.outline) {
                    *p = (*p + by).tidy();
                }
                let corners: Vec<Pt> = shape
                    .walls
                    .iter()
                    .filter_map(|w| floor.wall(*w))
                    .flat_map(|w| [w.a, w.b])
                    .collect();
                self.move_points(f, &corners, by);
            }
            AddOpening { wall, kind, offset, width, height, sill } => {
                let (f, w) = self.wall_index(wall)?;
                let (dw, dh, ds) = match kind {
                    OpeningKind::Door => (900.0, 2050.0, 0.0),
                    OpeningKind::Window => (1200.0, 1400.0, 900.0),
                    OpeningKind::Opening => (1000.0, 2100.0, 0.0),
                };
                let id = self.fresh_id();
                let offset = offset.unwrap_or(self.floors[f].walls[w].len() / 2.0);
                let opening = Opening {
                    id,
                    wall,
                    kind,
                    offset,
                    width: width.unwrap_or(dw),
                    height: height.unwrap_or(dh),
                    sill: sill.unwrap_or(ds),
                    flip_hinge: false,
                    flip_side: false,
                    closed: false,
                    frame: None,
                    leaf: None,
                    strip: None,
                };
                self.floors[f].check_opening(&opening)?;
                self.floors[f].openings.push(opening);
                return Ok(vec![id]);
            }
            UpdateOpening {
                id,
                wall,
                offset,
                width,
                height,
                sill,
                flip_hinge,
                flip_side,
                closed,
                frame,
                leaf,
                strip,
            } => {
                let frame = self.changed_material(frame)?;
                let leaf = self.changed_material(leaf)?;
                let strip = self.changed_material(strip)?;
                let (f, o) = self
                    .find("door or window", id, |f| f.openings.iter().position(|o| o.id == id))?;
                let mut opening = self.floors[f].openings[o].clone();
                if let Some(wall) = wall {
                    if self.floors[f].wall(wall).is_none() {
                        return Err(CommandError::NotFound {
                            what: "wall on this floor",
                            id: wall,
                        });
                    }
                    opening.wall = wall;
                }
                set(&mut opening.offset, offset);
                set(&mut opening.width, width);
                set(&mut opening.height, height);
                set(&mut opening.sill, sill);
                set(&mut opening.flip_hinge, flip_hinge);
                set(&mut opening.flip_side, flip_side);
                if closed.is_some() && opening.kind != OpeningKind::Door {
                    return invalid("only doors can be closed and opened");
                }
                set(&mut opening.closed, closed);
                if (leaf.is_some() || strip.is_some()) && opening.kind != OpeningKind::Door {
                    return invalid("only doors have a leaf and a strip");
                }
                if frame.is_some() && opening.kind == OpeningKind::Opening {
                    return invalid("an empty opening has no frame");
                }
                set(&mut opening.frame, frame);
                set(&mut opening.leaf, leaf);
                set(&mut opening.strip, strip);
                self.floors[f].check_opening(&opening)?;
                self.floors[f].openings[o] = opening;
            }
            AddItem {
                floor,
                model,
                at,
                rotation,
                flipped,
                size,
                elevation,
                name,
                material,
                light,
            } => {
                let f = self.floor_index(floor)?;
                let Some(source) = self.model(&model) else {
                    return Err(CommandError::UnknownKey { what: "model", key: model });
                };
                let item = Item {
                    id: self.next_id,
                    name: match name {
                        Some(n) => clean_name(&n)?,
                        None => source.name.clone(),
                    },
                    size: check_size(size.unwrap_or(source.size))?,
                    model,
                    at: point(at)?,
                    rotation: finite(rotation)?.rem_euclid(360.0),
                    flipped,
                    elevation: within(elevation, 0.0, 20_000.0, "elevation")?,
                    material: self.checked_material(material)?,
                    light: check_light(light)?,
                };
                let id = self.fresh_id();
                self.floors[f].items.push(item);
                return Ok(vec![id]);
            }
            UpdateItem { id, at, rotation, flipped, size, elevation, name, material, light } => {
                let (f, i) = self.find("item", id, |f| f.items.iter().position(|i| i.id == id))?;
                let material = self.changed_material(material)?;
                let item = &mut self.floors[f].items[i];
                set(&mut item.at, at.map(point).transpose()?);
                set(
                    &mut item.rotation,
                    rotation.map(finite).transpose()?.map(|r| r.rem_euclid(360.0)),
                );
                set(&mut item.flipped, flipped);
                set(&mut item.size, size.map(check_size).transpose()?);
                set(
                    &mut item.elevation,
                    elevation.map(|e| within(e, 0.0, 20_000.0, "elevation")).transpose()?,
                );
                set(&mut item.name, name.map(|n| clean_name(&n)).transpose()?);
                set(&mut item.material, material);
                if let Some(light) = check_light(light)? {
                    item.light = Some(light);
                }
            }
            Remove { ids } => {
                let kinds = self.kinds();
                for id in ids {
                    match kinds.get(&id) {
                        None => return Err(CommandError::NotFound { what: "object", id }),
                        Some(&"floor") if self.floors.len() == 1 => {
                            return invalid("a project needs at least one floor");
                        }
                        Some(&"room") => self.remove_room(id),
                        Some(_) => {}
                    }
                    self.floors.retain(|f| f.id != id);
                    for f in &mut self.floors {
                        f.walls.retain(|w| w.id != id);
                        f.openings.retain(|o| o.id != id);
                        f.items.retain(|i| i.id != id);
                        f.rooms.iter_mut().for_each(|r| r.patches.retain(|p| p.id != id));
                    }
                }
            }
            AddModel { model } => {
                check_key(&model.key)?;
                clean_name(&model.name)?;
                check_size(model.size)?;
                check_light(model.light)?;
                if self.model(&model.key).is_some() {
                    return invalid(format!("there already is a model called '{}'", model.key));
                }
                self.models.push(model);
            }
            RemoveModel { key } => {
                let Some(i) = self.models.iter().position(|m| m.key == key) else {
                    return Err(CommandError::UnknownKey { what: "imported model", key });
                };
                let uses = self.floors.iter().flat_map(|f| &f.items).filter(|i| i.model == key);
                match uses.count() {
                    0 => drop(self.models.remove(i)),
                    n => return invalid(format!("'{key}' is still placed {n} times")),
                }
            }
            SetMaterial { material } => {
                check_key(&material.key)?;
                clean_name(&material.name)?;
                if parse_color(&material.color).is_none() {
                    return invalid(format!("'{}' is not a #rrggbb colour", material.color));
                }
                within(material.tile, 1.0, 100_000.0, "tile size")?;
                within(material.roughness, 0.0, 1.0, "roughness")?;
                within(material.metallic, 0.0, 1.0, "metallic")?;
                if crate::catalog::materials().iter().any(|m| m.key == material.key) {
                    return invalid(format!("'{}' is built in; choose another key", material.key));
                }
                match self.materials.iter_mut().find(|m| m.key == material.key) {
                    Some(m) => *m = material,
                    None => self.materials.push(material),
                }
            }
            RemoveMaterial { key } => {
                let Some(i) = self.materials.iter().position(|m| m.key == key) else {
                    return Err(CommandError::UnknownKey { what: "project material", key });
                };
                let used = self.facade == key
                    || self.floors.iter().any(|f| {
                        let made = |o: &Opening| {
                            [&o.frame, &o.leaf, &o.strip].contains(&&Some(key.clone()))
                        };
                        f.items.iter().any(|i| i.material.as_ref() == Some(&key))
                            || f.openings.iter().any(made)
                            || f.rooms.iter().any(|r| {
                                [&r.floor_material, &r.wall_material, &r.ceiling_material]
                                    .contains(&&key)
                                    || r.patches.iter().any(|p| p.material == key)
                            })
                    });
                if used {
                    return invalid(format!("'{key}' is still in use"));
                }
                self.materials.remove(i);
            }
            SetUnderlay { floor, underlay } => {
                let f = self.floor_index(floor)?;
                if let Some(u) = &underlay {
                    point(u.at)?;
                    within(u.mm_per_px, 1e-3, 1e5, "image scale")?;
                    within(u.opacity, 0.0, 1.0, "opacity")?;
                }
                self.floors[f].underlay = underlay;
            }
            CalibrateUnderlay { floor, from, to, length } => {
                let f = self.floor_index(floor)?;
                let (from, to) = (point(from)?, point(to)?);
                let length = within(length, 1.0, MAX_COORDINATE, "length")?;
                let Some(u) = &mut self.floors[f].underlay else {
                    return invalid("this floor has no plan image to scale");
                };
                if from.dist(to) < EPS {
                    return invalid("choose two different points");
                }
                let k = length / from.dist(to);
                u.mm_per_px = within(u.mm_per_px * k, 1e-3, 1e5, "image scale")?;
                u.at = (from + (u.at - from) * k).tidy();
            }
        }
        Ok(Vec::new())
    }

    /// Restores everything that depends on the walls after a change.
    fn settle(&mut self, before: &[(Id, Layout)]) -> Result<()> {
        for f in 0..self.floors.len() {
            let floor = &mut self.floors[f];
            floor.walls.retain(|w| !w.is_empty());
            let walls = &floor.walls;
            floor.openings.retain(|o| walls.iter().any(|w| w.id == o.wall));
            for i in 0..floor.openings.len() {
                // Keep openings on walls that got shorter.
                let len = floor.wall(floor.openings[i].wall).map_or(0.0, Wall::len);
                let o = &mut floor.openings[i];
                let reach = o.width / 2.0 + MARGIN;
                if len >= 2.0 * reach {
                    o.offset = tidy(o.offset.clamp(reach, len - reach));
                }
                floor.check_opening(&floor.openings[i])?;
            }
            let id = self.floors[f].id;
            let old = before.iter().find(|(i, _)| *i == id).map(|(_, l)| l);
            self.sync_rooms(f, old.unwrap_or(&Layout::default()));
        }
        Ok(())
    }

    /// Creates, keeps and drops [`Room`]s so there is one per closed space.
    /// A space is the same room as before if it has mostly the same walls.
    fn sync_rooms(&mut self, f: usize, before: &Layout) {
        let layout = Layout::of(&self.floors[f]);
        let old = std::mem::take(&mut self.floors[f].rooms);
        let mut pairs: Vec<(f64, usize, Id)> = Vec::new();
        for (i, shape) in layout.rooms.iter().enumerate() {
            for room in &old {
                let holds_anchor = shape.contains(room.anchor);
                let kept = before.room(room.id).map_or(0.0, |b| {
                    let common = b.walls.iter().filter(|w| shape.walls.contains(w)).count();
                    common as f64 / (b.walls.len() + shape.walls.len() - common) as f64
                });
                // Rooms can share a wall without having anything to do with each other.
                if holds_anchor || kept > 0.5 {
                    pairs.push((kept + if holds_anchor { 0.3 } else { 0.0 }, i, room.id));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.2, a.1).cmp(&(b.2, b.1))));
        let mut matched: Vec<Option<Id>> = vec![None; layout.rooms.len()];
        for (_, i, id) in pairs {
            if matched[i].is_none() && !matched.contains(&Some(id)) {
                matched[i] = Some(id);
            }
        }
        for (shape, id) in layout.rooms.iter().zip(matched) {
            let room = match old.iter().find(|r| Some(r.id) == id) {
                Some(r) => Room { anchor: shape.center.tidy(), ..r.clone() },
                None => {
                    let used = |n: usize| {
                        let name = format!("Room {n}");
                        self.floors
                            .iter()
                            .flat_map(|f| &f.rooms)
                            .chain(&old)
                            .any(|r| r.name == name)
                    };
                    let n = (1..).find(|n| !used(*n)).expect("endless range");
                    Room {
                        id: self.fresh_id(),
                        name: format!("Room {n}"),
                        anchor: shape.center.tidy(),
                        floor_material: "oak".into(),
                        wall_material: "plaster".into(),
                        ceiling_material: "ceiling".into(),
                        patches: Vec::new(),
                    }
                }
            };
            self.floors[f].rooms.push(room);
        }
        self.floors[f].rooms.sort_by_key(|r| r.id);
    }

    /// Adds a wall, leaving out stretches where one already stands.
    fn add_wall(
        &mut self,
        f: usize,
        a: Pt,
        b: Pt,
        thickness: f64,
        height: Option<f64>,
    ) -> Result<Vec<Id>> {
        let (len, dir) = (a.dist(b), (b - a).unit());
        let mut free: Vec<(f64, f64)> = vec![(0.0, len)];
        for w in &self.floors[f].walls {
            let side = |p: Pt| (p - a).cross(dir).abs();
            if side(w.a) > EPS || side(w.b) > EPS {
                continue;
            }
            let (s, t) = ((w.a - a).dot(dir), (w.b - a).dot(dir));
            let (s, t) = (s.min(t), s.max(t));
            free = free
                .into_iter()
                .flat_map(|(from, to)| [(from, to.min(s)), (from.max(t), to)])
                .filter(|(from, to)| to - from > EPS)
                .collect();
        }
        let mut ids = Vec::new();
        for (from, to) in free {
            let id = self.fresh_id();
            let at = |t: f64| {
                if t == 0.0 {
                    a
                } else if t == len {
                    b
                } else {
                    (a + dir * t).tidy()
                }
            };
            self.floors[f].walls.push(Wall { id, a: at(from), b: at(to), thickness, height });
            ids.push(id);
        }
        Ok(ids)
    }

    /// Moves all wall ends that sit on any of `points`.
    fn move_points(&mut self, f: usize, points: &[Pt], by: Pt) {
        for w in &mut self.floors[f].walls {
            for end in [&mut w.a, &mut w.b] {
                if points.iter().any(|p| p.near(*end)) {
                    *end = (*end + by).tidy();
                }
            }
        }
    }

    /// Pulls a point onto an existing wall end or centre line within tolerance.
    fn join(&self, f: usize, p: Pt) -> Pt {
        let walls = &self.floors[f].walls;
        let ends = walls.iter().flat_map(|w| [w.a, w.b]);
        ends.into_iter().find(|e| e.near(p)).unwrap_or(p)
    }

    fn remove_room(&mut self, id: Id) {
        for floor in &mut self.floors {
            let layout = Layout::of(floor);
            let Some(shape) = layout.room(id) else { continue };
            let shared = |wall: Id| {
                let faces =
                    layout.pieces.iter().filter(|p| p.wall == wall).flat_map(|p| [p.left, p.right]);
                faces.filter_map(|f| f.room).any(|r| r != id)
            };
            floor.walls.retain(|w| !shape.walls.contains(&w.id) || shared(w.id));
        }
    }

    fn floor_index(&self, id: Option<Id>) -> Result<usize> {
        let Some(id) = id else { return Ok(0) };
        self.floors
            .iter()
            .position(|f| f.id == id)
            .ok_or(CommandError::NotFound { what: "floor", id })
    }

    fn find(
        &self,
        what: &'static str,
        id: Id,
        position: impl Fn(&Floor) -> Option<usize>,
    ) -> Result<(usize, usize)> {
        self.floors
            .iter()
            .enumerate()
            .find_map(|(f, floor)| position(floor).map(|i| (f, i)))
            .ok_or(CommandError::NotFound { what, id })
    }

    fn wall_index(&self, id: Id) -> Result<(usize, usize)> {
        self.find("wall", id, |f| f.walls.iter().position(|w| w.id == id))
    }

    fn room_index(&self, id: Id) -> Result<(usize, usize)> {
        self.find("room", id, |f| f.rooms.iter().position(|r| r.id == id))
    }

    /// Checks that an outline makes a patch on the floor of a room.
    fn check_patch(&self, f: usize, room: Id, outline: Vec<Pt>) -> Result<Vec<Pt>> {
        let mut outline = outline.into_iter().map(point).collect::<Result<Vec<_>>>()?;
        outline.dedup_by(|a, b| a.near(*b));
        if outline.len() > 1 && outline[0].near(outline[outline.len() - 1]) {
            outline.pop();
        }
        if outline.len() < 3 || geom::signed_area(&outline).abs() < 100.0 {
            return invalid("a floor patch needs at least three corners that span an area");
        }
        if crosses_itself(&outline) {
            return invalid("the outline of the floor patch crosses itself");
        }
        let layout = Layout::of(&self.floors[f]);
        let inside = layout.room(room).is_some_and(|s| {
            !geom::intersection(&[(s.outline.clone(), s.holes.clone())], &outline).is_empty()
        });
        if inside { Ok(outline) } else { invalid("the floor patch lies outside its room") }
    }

    /// A change of a material that may also be left to the default, which is "".
    fn changed_material(&self, key: Option<String>) -> Result<Option<Option<String>>> {
        match key {
            Some(key) if key.is_empty() => Ok(Some(None)),
            key => Ok(self.checked_material(key)?.map(Some)),
        }
    }

    fn checked_material(&self, key: Option<String>) -> Result<Option<String>> {
        match key {
            Some(key) if self.material(&key).is_none() => {
                Err(CommandError::UnknownKey { what: "material", key })
            }
            key => Ok(key),
        }
    }
}

impl Floor {
    /// Checks that an opening fits its wall and keeps clear of its neighbours.
    fn check_opening(&self, o: &Opening) -> Result<()> {
        let Some(wall) = self.wall(o.wall) else {
            return Err(CommandError::NotFound { what: "wall", id: o.wall });
        };
        let what = match o.kind {
            OpeningKind::Door => "door",
            OpeningKind::Window => "window",
            OpeningKind::Opening => "opening",
        };
        within(o.width, 100.0, 50_000.0, "width")?;
        within(o.height, 100.0, 20_000.0, "height")?;
        within(o.sill, 0.0, 20_000.0, "sill height")?;
        finite(o.offset)?;
        let reach = o.width / 2.0 + MARGIN;
        if o.offset < reach - 0.02 || o.offset > wall.len() - reach + 0.02 {
            return invalid(format!(
                "the {what} ({:.0} mm wide) does not fit there on wall {} ({:.0} mm long)",
                o.width,
                wall.id,
                wall.len()
            ));
        }
        if o.sill + o.height > wall.height.unwrap_or(self.height) {
            return invalid(format!("the {what} is higher than its wall"));
        }
        let clash = self.openings.iter().any(|p| {
            p.id != o.id
                && p.wall == o.wall
                && (p.offset - o.offset).abs() < (p.width + o.width) / 2.0 + MARGIN - 0.02
        });
        if clash {
            return invalid(format!("the {what} overlaps another opening in wall {}", wall.id));
        }
        Ok(())
    }
}

/// Moves each edge of a ring outwards by `by`.
fn grow(ring: &[Pt], by: f64) -> Vec<Pt> {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (p, q, r) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let (d, e) = ((q - p).unit(), (r - q).unit());
            let (u, v) = (q - d.perp() * by, q - e.perp() * by);
            geom::line_intersection(u, d, v, e).unwrap_or(u)
        })
        .collect()
}

fn crosses_itself(ring: &[Pt]) -> bool {
    let n = ring.len();
    let side = |a: Pt, b: Pt, p: Pt| (b - a).cross(p - a);
    (0..n).any(|i| {
        (i + 2..n).filter(|j| (j + 1) % n != i).any(|j| {
            let (a, b, c, d) = (ring[i], ring[i + 1], ring[j], ring[(j + 1) % n]);
            side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
        })
    })
}

fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

fn finite(v: f64) -> Result<f64> {
    if v.is_finite() { Ok(v) } else { invalid("numbers must be finite") }
}

fn within(v: f64, min: f64, max: f64, what: &str) -> Result<f64> {
    if (min..=max).contains(&v) {
        Ok(v)
    } else {
        invalid(format!("{what} must be between {min} and {max}, not {v}"))
    }
}

fn point(p: Pt) -> Result<Pt> {
    within(p.x, -MAX_COORDINATE, MAX_COORDINATE, "x")?;
    within(p.y, -MAX_COORDINATE, MAX_COORDINATE, "y")?;
    Ok(p.tidy())
}

fn check_height(h: f64) -> Result<f64> {
    within(h, 300.0, 20_000.0, "height")
}

fn check_thickness(t: f64) -> Result<f64> {
    within(t, 10.0, 2_000.0, "wall thickness")
}

fn check_size(size: [f64; 3]) -> Result<[f64; 3]> {
    for v in size {
        within(v, 1.0, 50_000.0, "size")?;
    }
    Ok(size)
}

fn check_light(lumens: Option<f64>) -> Result<Option<f64>> {
    lumens.map(|l| within(l, 0.0, 20_000.0, "light")).transpose()
}

fn check_key(key: &str) -> Result<()> {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if key.is_empty() || key.len() > 64 || !key.chars().all(ok) {
        return invalid(format!("'{key}' is not a key (letters, digits, - and _)"));
    }
    Ok(())
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return invalid("a name needs 1 to 100 characters");
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;

    fn rect(x: f64, y: f64, w: f64, d: f64) -> Command {
        AddRoom {
            floor: None,
            points: vec![pt(x, y), pt(x + w, y), pt(x + w, y + d), pt(x, y + d)],
            inside: false,
            name: None,
            thickness: Some(100.0),
        }
    }

    fn home() -> Project {
        let mut p = Project::new("Test");
        p.apply(&[rect(0., 0., 4000., 3000.), rect(4000., 0., 3000., 3000.)]).unwrap();
        p
    }

    fn area(p: &Project, room: Id) -> f64 {
        Layout::of(&p.floors[0]).room(room).unwrap().area / 1e6
    }

    fn door(wall: Id) -> Command {
        AddOpening {
            wall,
            kind: OpeningKind::Door,
            offset: None,
            width: None,
            height: None,
            sill: None,
        }
    }

    fn resize(id: Id, width: Option<f64>, depth: Option<f64>) -> Command {
        ResizeRoom { id, width, depth }
    }

    #[test]
    fn neighbouring_rooms_share_a_wall() {
        let p = home();
        assert_eq!(p.floors[0].walls.len(), 7);
        assert_eq!(p.floors[0].rooms.len(), 2);
        assert_eq!(p.floors[0].rooms[1].name, "Room 2");
    }

    #[test]
    fn inside_rooms_have_exactly_the_asked_size() {
        let mut p = Project::new("Test");
        let ids = p
            .apply(&[AddRoom {
                floor: None,
                points: vec![pt(0., 0.), pt(0., 3000.), pt(4000., 3000.), pt(4000., 0.)],
                inside: true,
                name: Some("Kitchen".into()),
                thickness: None,
            }])
            .unwrap();
        assert!((area(&p, ids[0]) - 12.0).abs() < 1e-9);
        assert_eq!(p.floors[0].room(ids[0]).unwrap().name, "Kitchen");
    }

    #[test]
    fn rooms_keep_their_identity_when_walls_move() {
        let mut p = home();
        let (a, b) = (p.floors[0].rooms[0].id, p.floors[0].rooms[1].id);
        p.apply(&[UpdateRoom {
            id: a,
            name: Some("Bedroom".into()),
            floor_material: Some("tile".into()),
            wall_material: None,
            ceiling_material: None,
        }])
        .unwrap();
        let shared = p.floors[0].walls.iter().find(|w| w.a.x == 4000. && w.b.x == 4000.);
        let id = shared.unwrap().id;
        // Far enough that the old centre ends up in the other room.
        p.apply(&[MoveWall { id, by: pt(-2500., 0.) }]).unwrap();
        assert_eq!(p.floors[0].rooms.len(), 2);
        assert!((area(&p, a) - 1.4 * 2.9).abs() < 1e-6, "{}", area(&p, a));
        assert_eq!(p.floors[0].room(a).unwrap().name, "Bedroom");
        assert!(p.floors[0].room(b).is_some());
    }

    #[test]
    fn patches_split_the_floor() {
        let mut p = home();
        let id = p.floors[0].rooms[0].id;
        let add = |x: f64, w: f64, material: &str| AddPatch {
            room: id,
            outline: vec![pt(x, 0.), pt(x + w, 0.), pt(x + w, 1050.), pt(x, 1050.)],
            material: material.into(),
        };
        let areas = |p: &Project| -> Vec<f64> {
            let f = &p.floors[0];
            let surfaces = Layout::of(f).room(id).unwrap().surfaces(f.room(id).unwrap());
            surfaces.iter().map(|s| (s.area() / 1e4).round() / 100.0).collect()
        };
        // The room is 3.9 m by 2.9 m from (50, 50); the patch reaches into the wall.
        let patch = p.apply(&[add(0., 1050., "tile")]).unwrap()[0];
        assert_eq!(areas(&p), [10.31, 1.0]);
        // A later patch covers the earlier one.
        p.apply(&[add(550., 1000., "concrete")]).unwrap();
        assert_eq!(areas(&p), [9.81, 0.5, 1.0]);

        assert!(p.apply(&[add(5000., 1000., "tile")]).is_err(), "in the other room");
        assert!(p.apply(&[add(0., 1000., "moss")]).is_err());
        let change = UpdatePatch { id: patch, outline: None, material: Some("concrete".into()) };
        p.apply(&[change, MoveRoom { id, by: pt(0., 500.) }]).unwrap();
        let moved = p.floors[0].patch(patch).unwrap();
        assert_eq!((moved.outline[0], &*moved.material), (pt(0., 500.), "concrete"));
        assert_eq!(areas(&p)[1..], [0.5, 1.0]);
        p.apply(&[Remove { ids: vec![patch] }]).unwrap();
        assert_eq!(areas(&p).len(), 2);
    }

    #[test]
    fn resizing_sets_the_inside_size() {
        let mut p = home();
        let id = p.floors[0].rooms[1].id;
        p.apply(&[resize(id, Some(5000.), Some(4000.))]).unwrap();
        assert!((area(&p, id) - 20.0).abs() < 1e-6);
    }

    #[test]
    fn moving_a_room_takes_its_furniture() {
        let mut p = Project::new("Test");
        let room = p.apply(&[rect(0., 0., 4000., 3000.)]).unwrap()[0];
        let add = |x| AddItem {
            floor: None,
            model: "sofa".into(),
            at: pt(x, 1000.),
            rotation: 0.,
            flipped: false,
            size: None,
            elevation: 0.,
            name: None,
            material: None,
            light: None,
        };
        p.apply(&[add(2000.), add(9000.)]).unwrap();
        p.apply(&[MoveRoom { id: room, by: pt(20_000., 0.) }]).unwrap();
        let xs: Vec<f64> = p.floors[0].items.iter().map(|i| i.at.x).collect();
        assert_eq!(xs, [22_000., 9000.]);
        assert_eq!(p.floors[0].rooms[0].id, room);
    }

    #[test]
    fn lamps_can_be_dimmed_and_switched_off() {
        let mut p = Project::new("Test");
        let add = |model: &str, light| AddItem {
            floor: None,
            model: model.into(),
            at: pt(0., 0.),
            rotation: 0.,
            flipped: false,
            size: None,
            elevation: 0.,
            name: None,
            material: None,
            light,
        };
        let ids = p.apply(&[add("floor-lamp", None), add("sofa", None)]).unwrap();
        let light = |p: &Project, id| p.light(p.floors[0].item(id).unwrap());
        assert!(light(&p, ids[0]).unwrap() > 0.0);
        assert_eq!(light(&p, ids[1]), None);
        let dim = |light: f64| {
            let command = serde_json::json!({ "op": "update_item", "id": ids[0], "light": light });
            serde_json::from_value::<Command>(command).unwrap()
        };
        p.apply(&[dim(0.0)]).unwrap();
        assert_eq!(light(&p, ids[0]), Some(0.0));
        assert!(p.apply(&[dim(-1.0)]).is_err());
        assert!(p.apply(&[add("sofa", Some(f64::NAN))]).is_err());
    }

    #[test]
    fn deleting_a_room_keeps_shared_walls() {
        let mut p = home();
        let (a, b) = (p.floors[0].rooms[0].id, p.floors[0].rooms[1].id);
        p.apply(&[Remove { ids: vec![a] }]).unwrap();
        assert_eq!(p.floors[0].walls.len(), 4);
        assert_eq!(p.floors[0].rooms.iter().map(|r| r.id).collect::<Vec<_>>(), [b]);
    }

    #[test]
    fn openings_must_fit() {
        let mut p = home();
        let wall = p.floors[0].walls[0].id;
        p.apply(&[door(wall)]).unwrap();
        assert!(p.apply(&[door(wall)]).unwrap_err().to_string().contains("overlaps"));
        let update = |width, height| UpdateOpening {
            id: p.floors[0].openings[0].id,
            wall: None,
            offset: None,
            width,
            height,
            sill: None,
            flip_hinge: None,
            flip_side: None,
            closed: None,
            frame: None,
            leaf: None,
            strip: None,
        };
        let (wide, tall) = (update(Some(5000.), None), update(None, Some(3000.)));
        assert!(p.apply(&[wide]).is_err());
        assert!(p.apply(&[tall]).is_err());
        // Shrinking the wall pushes the door along, until it cannot fit.
        let room = p.floors[0].rooms[0].id;
        p.apply(&[resize(room, Some(1500.), None)]).unwrap();
        let o = &p.floors[0].openings[0];
        assert!(o.offset + o.width / 2. <= 1600.);
        let before = p.clone();
        assert!(p.apply(&[resize(room, Some(500.), None)]).is_err());
        assert_eq!(p, before);
    }

    #[test]
    fn only_doors_close() {
        let mut p = home();
        let wall = |i: usize| p.floors[0].walls[i].id;
        let window = AddOpening {
            wall: wall(1),
            kind: OpeningKind::Window,
            offset: None,
            width: None,
            height: None,
            sill: None,
        };
        let ids = p.apply(&[door(wall(0)), window]).unwrap();
        let close = |id, closed| UpdateOpening {
            id,
            wall: None,
            offset: None,
            width: None,
            height: None,
            sill: None,
            flip_hinge: None,
            flip_side: None,
            closed: Some(closed),
            frame: None,
            leaf: None,
            strip: None,
        };
        assert!(!p.floors[0].openings[0].closed, "new doors stand open");
        p.apply(&[close(ids[0], true)]).unwrap();
        assert!(p.floors[0].openings[0].closed);
        p.apply(&[close(ids[0], false)]).unwrap();
        assert!(!p.floors[0].openings[0].closed);
        assert!(p.apply(&[close(ids[1], true)]).is_err());
    }

    #[test]
    fn splitting_moves_openings_to_the_right_half() {
        let mut p = home();
        let wall = p.floors[0].walls[0].id;
        p.apply(&[door(wall)]).unwrap();
        assert!(p.apply(&[SplitWall { id: wall, at: pt(2000., 0.) }]).is_err());
        let new = p.apply(&[SplitWall { id: wall, at: pt(1000., 50.) }]).unwrap()[0];
        let o = &p.floors[0].openings[0];
        assert_eq!((o.wall, o.offset), (new, 1000.));
        assert_eq!(p.floors[0].rooms.len(), 2);
    }

    #[test]
    fn batches_are_all_or_nothing() {
        let mut p = home();
        let before = p.clone();
        let bad = Remove { ids: vec![9999] };
        assert!(p.apply(&[rect(0., 5000., 2000., 2000.), bad]).is_err());
        assert_eq!(p, before);
    }

    #[test]
    fn nonsense_is_rejected() {
        let mut p = Project::new("Test");
        let nan = AddWall {
            floor: None,
            a: pt(f64::NAN, 0.),
            b: pt(1., 1.),
            thickness: None,
            height: None,
        };
        assert!(p.apply(&[nan]).is_err());
        let bow = vec![pt(0., 0.), pt(3000., 3000.), pt(3000., 0.), pt(0., 2000.)];
        let bow = AddRoom { floor: None, points: bow, inside: false, name: None, thickness: None };
        assert!(p.apply(&[bow]).unwrap_err().to_string().contains("crosses itself"));
        let ground = p.floors[0].id;
        assert!(p.apply(&[Remove { ids: vec![ground] }]).is_err());
        assert!(serde_json::from_str::<Command>(r#"{"op":"set_sun","angle":3}"#).is_err());
    }

    #[test]
    fn calibration_scales_around_the_first_point() {
        let mut p = Project::new("Test");
        let u = Underlay {
            asset: "x".into(),
            pixels: [1000, 800],
            at: pt(0., 0.),
            mm_per_px: 10.,
            opacity: 0.5,
        };
        let (from, to) = (pt(1000., 1000.), pt(2000., 1000.));
        p.apply(&[
            SetUnderlay { floor: None, underlay: Some(u) },
            CalibrateUnderlay { floor: None, from, to, length: 4000. },
        ])
        .unwrap();
        let u = p.floors[0].underlay.as_ref().unwrap();
        assert_eq!((u.mm_per_px, u.at), (40., pt(-3000., -3000.)));
    }

    #[test]
    fn projects_survive_json() {
        let p = home();
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }

    #[test]
    fn lighting_starts_from_a_look() {
        let mut p = Project::new("Test");
        let mut run = |json: &str| {
            let done = p.apply(&[serde_json::from_str(json).unwrap()]).map(|_| p.lighting);
            done.map_err(|e| e.to_string())
        };
        let studio = run(r#"{"op": "set_lighting", "look": "studio"}"#).unwrap();
        assert_eq!(studio.look(), Some(Look::Studio));
        let own = run(r#"{"op": "set_lighting", "contrast": 0.5}"#).unwrap();
        assert_eq!(own, Lighting { contrast: 0.5, ..studio });
        assert_eq!(own.look(), None);
        let bad = run(r#"{"op": "set_lighting", "look": "natural", "warmth": 2}"#);
        assert!(bad.unwrap_err().contains("warmth"));
        assert_eq!(p.lighting, own);
    }

    #[test]
    fn projects_from_before_there_was_lighting_get_the_natural_one() {
        let mut json = serde_json::to_value(home()).unwrap();
        json.as_object_mut().unwrap().remove("lighting").unwrap();
        assert_eq!(serde_json::from_value::<Project>(json).unwrap().lighting, Lighting::default());
    }
}
