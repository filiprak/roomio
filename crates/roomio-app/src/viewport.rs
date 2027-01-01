//! The 3D side of the window: cameras, mouse and keyboard in 3D.

use crate::editor::Tool;
use crate::engine::{Engine, Job, Picture, Preview};
use crate::frame::{self, FrameImage, render_image};
use crate::workspace::Workspace;
use glam::{Vec2, Vec3};
use gpui::{
    Bounds, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Rgba, ScrollDelta, ScrollEvent,
    Styled, Window, canvas, div, prelude::FluentBuilder,
};
use roomio_core::{Id, Layout, Project, Pt, pt};
use roomio_io::Scene;
use roomio_render::{Camera, Options, Orbit};
use roomio_store::Settings;
use roomio_ui::{IconName, Segmented, ToolButton, hint, palette, space};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

/// Metres per second.
const WALK_SPEED: f32 = 2.0;
/// The same for going up and down.
const RISE_SPEED: f32 = 0.8;
/// Metres that the eyes stay away from floor and ceiling.
const CLEARANCE: f32 = 0.1;
/// Radians per second, for the arrow keys.
const TURN_SPEED: f32 = 1.6;
/// Pointer travel in pixels that still counts as a click.
const CLICK: f32 = 4.0;
/// Width of the lines along edges, in pixels of the interface.
const OUTLINE: f32 = 1.25;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// Orbit around the model, or look around while walking.
    Look,
    Pan,
    /// Work on the plan through the 3D picture, at this height in metres.
    Plan(f32),
}

struct Press {
    drag: Drag,
    start: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
}

#[derive(Default)]
pub(crate) struct Viewport {
    engine: Option<Engine>,
    image: FrameImage,
    scene: Option<Arc<Scene>>,
    problem: Option<String>,
    asked: Option<Job>,
    /// The project as last sent to the engine, and the editor stamp it had.
    project: Option<(u64, Arc<Project>)>,
    bounds: Bounds<Pixels>,
    orbit: Option<Orbit>,
    /// Set while in first person.
    walk: Option<Camera>,
    press: Option<Press>,
    held: HashSet<String>,
    ticked: Option<Instant>,
}

impl Viewport {
    /// Forgets the old project but keeps the engine.
    pub fn reset(&mut self) {
        let engine = self.engine.take();
        let image = std::mem::take(&mut self.image);
        *self = Self { engine, image, bounds: self.bounds, ..Self::default() };
    }

    pub fn order(&self, preview: Preview) {
        if let Some(engine) = &self.engine {
            engine.preview(preview);
        }
    }

    pub fn is_walking(&self) -> bool {
        self.walk.is_some()
    }

    /// The mouse is being used in 3D, even if it left the picture.
    pub fn is_busy(&self) -> bool {
        self.press.is_some()
    }

    pub fn fit(&mut self) {
        self.orbit = None;
    }

    /// Takes a key for walking. Returns whether it was used.
    pub fn key_down(&mut self, key: &str) -> bool {
        let used = self.walk.is_some()
            && matches!(key, "w" | "a" | "s" | "d" | "q" | "e" | "up" | "down" | "left" | "right");
        if used {
            self.held.insert(key.into());
        }
        used
    }

    /// Keys released in another window are never reported here.
    pub fn release_keys(&mut self) {
        self.held.clear();
    }

    pub fn key_up(&mut self, key: &str) {
        self.held.remove(key);
    }

    fn camera(&self) -> Option<Camera> {
        self.walk.or(self.orbit.map(|o| o.camera()))
    }

    fn aspect(&self) -> f32 {
        self.bounds.size.width / self.bounds.size.height.max(gpui::px(1.0))
    }

    /// Where the pointer's line of sight starts and where it goes.
    fn ray(&self, at: Point<Pixels>) -> Option<(Vec3, Vec3)> {
        let p = at - self.bounds.origin;
        let at = Vec2::new(p.x / self.bounds.size.width, p.y / self.bounds.size.height);
        let camera = self.camera()?;
        Some((camera.eye, camera.ray(at, self.aspect())))
    }

    /// The object under the pointer and the point of it that was hit.
    fn pick(&self, at: Point<Pixels>) -> Option<(Id, Vec3)> {
        let (eye, ray) = self.ray(at)?;
        let (id, distance) = self.scene.as_ref()?.pick(eye, ray, self.walk.is_some())?;
        Some((id, eye + ray * distance))
    }

    /// Where the pointer meets a level plane, in plan coordinates.
    fn on_level(&self, at: Point<Pixels>, height: f32) -> Option<Pt> {
        let (eye, ray) = self.ray(at)?;
        let t = (height - eye.y) / ray.y;
        // Near the horizon a pixel is many metres; that is no use for placing.
        (t > 0.0 && t < 100.0).then(|| to_plan(eye + ray * t))
    }
}

fn to_plan(p: Vec3) -> Pt {
    pt(p.x as f64 * 1000.0, p.z as f64 * 1000.0)
}

/// The engine's tone curve backwards, for greys, so the backdrop comes out as
/// the exact colour of the interface around it.
pub(crate) fn backdrop(color: gpui::Hsla) -> [f32; 3] {
    let c = Rgba::from(color);
    let linear = [c.r, c.g, c.b]
        .map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    let peak = linear.into_iter().fold(1e-4, f32::max);
    let (start, d) = (0.76, 0.24);
    let before = if peak < start { peak } else { d * d / (1.0 - peak.min(0.99)) - d + start };
    linear.map(|v| v * before / peak + 0.04)
}

impl Workspace {
    pub(crate) fn start_engine(&mut self, cx: &mut Context<Self>) {
        if self.viewport.engine.is_some() || self.viewport.problem.is_some() {
            return;
        }
        let (engine, pictures) = Engine::start();
        self.viewport.engine = Some(engine);
        cx.spawn(async move |this, cx| {
            while let Ok(picture) = pictures.recv().await {
                let alive = this.update(cx, |this, cx| {
                    match picture {
                        Ok(Picture::View { frame, scene }) => {
                            this.viewport.image.set(frame, cx);
                            this.viewport.scene = Some(scene);
                            this.viewport.problem = None;
                        }
                        Ok(Picture::Preview { asset, frame }) => {
                            let image = render_image(frame.width, frame.height, frame.bgra);
                            this.previews.insert(asset, image);
                        }
                        Err(e) => this.viewport.problem = Some(e),
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Asks for a new picture if anything visible changed since the last one.
    pub(crate) fn update_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stamp = self.editor.stamp;
        if self.viewport.project.as_ref().is_none_or(|(s, _)| *s != stamp) {
            self.viewport.project = Some((stamp, Arc::new(self.editor.project().clone())));
        }
        self.walk_on(window);
        self.start_engine(cx);

        let floor = self.editor.floor();
        let base = (self.editor.project().floor_elevation(floor.id) / 1000.0) as f32;
        let (floor_id, ceiling) = (floor.id, (floor.height / 1000.0) as f32);
        let size = self.viewport.bounds.size;
        let sized = size.width > gpui::px(8.0) && size.height > gpui::px(8.0);
        if self.viewport.orbit.is_none() && sized {
            let points = floor.walls.iter().flat_map(|w| [w.a, w.b]);
            let (lo, hi) =
                roomio_core::geom::bounds(points).unwrap_or((pt(0.0, 0.0), pt(8e3, 6e3)));
            let at = |p: Pt, y| Vec3::new((p.x / 1e3) as f32, y, (p.y / 1e3) as f32);
            let (lo, hi) = (at(lo, 0.0), at(hi, base + ceiling));
            let (center, radius) = ((lo + hi) / 2.0, (hi - lo).length() / 2.0);
            self.viewport.orbit = Some(Orbit::around(center, radius, self.viewport.aspect()));
        }
        let scale = window.scale_factor();
        let pixels = |v: Pixels| (f32::from(v) * scale).round() as u32;
        let (width, height) = (pixels(size.width), pixels(size.height));
        let (Some(camera), Some((_, project))) = (self.viewport.camera(), &self.viewport.project)
        else {
            return;
        };
        if width < 8 || height < 8 {
            return;
        }
        let walking = self.viewport.is_walking();
        let job = Job {
            project: project.clone(),
            file: self.editor.store.path().to_path_buf(),
            floor: floor_id,
            camera,
            options: Options {
                width,
                height,
                roof: walking,
                sky: walking,
                backdrop: backdrop(palette(cx).paper),
                // Inside, one wants to see the home as it is.
                highlight: if walking { Vec::new() } else { self.editor.selection().to_vec() },
                exposure: 0.0,
                outlines: if self.settings.outlines { OUTLINE * scale } else { 0.0 },
                lit: self.settings.realistic,
            },
            light_resolution: self.settings.light_resolution,
        };
        if self.viewport.asked.as_ref() != Some(&job)
            && let Some(engine) = &self.viewport.engine
        {
            engine.request(job.clone());
            self.viewport.asked = Some(job);
        }
    }

    /// Moves the first-person camera for as long as keys are held.
    fn walk_on(&mut self, window: &mut Window) {
        let (low, high) = self.headroom();
        let v = &mut self.viewport;
        let Some(camera) = v.walk.as_mut().filter(|_| !v.held.is_empty()) else {
            v.ticked = None;
            return;
        };
        let now = Instant::now();
        let time = v.ticked.map_or(0.016, |t| (now - t).as_secs_f32().min(0.1));
        v.ticked = Some(now);
        let axis = |plus: &[&str], minus: &[&str]| {
            let any = |keys: &[&str]| keys.iter().any(|k| v.held.contains(*k)) as i32 as f32;
            any(plus) - any(minus)
        };
        camera.yaw += axis(&["right"], &["left"]) * TURN_SPEED * time;
        let ahead = Vec3::new(camera.yaw.sin(), 0.0, -camera.yaw.cos());
        let step =
            ahead * axis(&["w", "up"], &["s", "down"]) + camera.right() * axis(&["d"], &["a"]);
        let run = if window.modifiers().shift { 2.5 } else { 1.0 };
        camera.eye += step.normalize_or_zero() * WALK_SPEED * run * time;
        let rise = axis(&["e"], &["q"]);
        if rise != 0.0 {
            camera.eye.y = (camera.eye.y + rise * RISE_SPEED * run * time).clamp(low, high);
        }
        window.request_animation_frame();
    }

    /// The lowest and highest place for the eyes on this floor, in metres.
    fn headroom(&self) -> (f32, f32) {
        let floor = self.editor.floor();
        let base = (self.editor.project().floor_elevation(floor.id) / 1000.0) as f32;
        let low = base + CLEARANCE;
        (low, (base + (floor.height / 1000.0) as f32 - CLEARANCE).max(low))
    }

    /// Where the eyes are according to the settings, in metres.
    fn eye_level(&self) -> f32 {
        let (low, high) = self.headroom();
        (low - CLEARANCE + (self.settings.eye_height / 1000.0) as f32).clamp(low, high)
    }

    /// Brings someone who is walking to the height in the settings.
    pub(crate) fn stand_up(&mut self) {
        let level = self.eye_level();
        if let Some(camera) = &mut self.viewport.walk {
            camera.eye.y = level;
        }
    }

    /// The field of view in the settings, in radians.
    fn fov(&self) -> f32 {
        // Someone may have edited the file by hand.
        let (low, high) = Settings::FOVS.into_inner();
        (self.settings.fov.clamp(low, high) as f32).to_radians()
    }

    /// Gives someone who is walking the field of view in the settings.
    pub(crate) fn widen_view(&mut self) {
        let fov = self.fov();
        if let Some(camera) = &mut self.viewport.walk {
            camera.fov = fov;
        }
    }

    /// Switches between looking from outside and walking inside.
    fn set_walking(&mut self, walking: bool, cx: &mut Context<Self>) {
        self.viewport.held.clear();
        let (level, fov) = (self.eye_level(), self.fov());
        self.viewport.walk = walking.then(|| {
            let floor = self.editor.floor();
            let base = (self.editor.project().floor_elevation(floor.id) / 1000.0) as f32;
            let layout = Layout::of(floor);
            let room = self
                .editor
                .selected()
                .and_then(|id| layout.room(id))
                .or_else(|| layout.rooms.iter().max_by(|a, b| a.area.total_cmp(&b.area)));
            match (room, &self.viewport.scene) {
                (Some(room), Some(scene)) => {
                    Camera { fov, ..Camera::in_room(room, base, level - base, scene) }
                }
                _ => {
                    let target = self.viewport.orbit.map_or(Vec3::ZERO, |o| o.target);
                    let eye = Vec3::new(target.x, level, target.z);
                    Camera::new(eye, eye + Vec3::NEG_Z, fov)
                }
            }
        });
        cx.notify();
    }

    /// Passes the pointer to the plan editor, which does snapping and checks.
    fn plan_point(&self, at: Point<Pixels>, height: f32) -> Option<Pt> {
        self.viewport.on_level(at, height).map(|p| self.editor.view.to_screen(p))
    }

    fn model_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.in_3d = true;
        let hit = self.viewport.pick(e.position);
        let floor = self.editor.floor();
        let base = (self.editor.project().floor_elevation(floor.id) / 1000.0) as f32;
        let add = e.modifiers.secondary(cx);
        let drag = if e.button != MouseButton::Left || self.space || e.modifiers.shift {
            Drag::Pan
        } else if self.editor.tool != Tool::Select {
            // Doors and windows go where the wall was clicked, the rest stands
            // on the floor.
            let on_wall = matches!(self.editor.tool, Tool::Opening(_));
            Drag::Plan(hit.filter(|_| on_wall).map_or(base, |(_, p)| p.y))
        } else {
            match hit {
                // Only what is already selected moves, so that turning the
                // view never shifts furniture by accident.
                Some((id, p))
                    if !add && self.editor.is_selected(id) && floor.item(id).is_some() =>
                {
                    Drag::Plan(p.y)
                }
                _ => Drag::Look,
            }
        };
        if let Drag::Plan(height) = drag {
            let Some(at) = self.plan_point(e.position, height) else { return };
            self.editor.pointer_down(at, false, false);
        }
        self.viewport.press =
            Some(Press { drag, start: e.position, last: e.position, moved: false });
        cx.notify();
    }

    fn model_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let height = f32::from(self.viewport.bounds.size.height).max(1.0);
        let Some(press) = &mut self.viewport.press else {
            // Show what a click would place.
            let tool = self.editor.tool != Tool::Select;
            if tool && e.pressed_button.is_none() && self.viewport.bounds.contains(&e.position) {
                let floor = self.editor.floor().id;
                let base = (self.editor.project().floor_elevation(floor) / 1000.0) as f32;
                let wall = matches!(self.editor.tool, Tool::Opening(_));
                let hit = if wall { self.viewport.pick(e.position) } else { None };
                if let Some(at) = self.plan_point(e.position, hit.map_or(base, |(_, p)| p.y)) {
                    self.editor.pointer_move(at);
                    cx.notify();
                }
            }
            return;
        };
        let from_start = e.position - press.start;
        press.moved |= f32::from(from_start.x).hypot(f32::from(from_start.y)) > CLICK;
        if !press.moved {
            return;
        }
        let by = e.position - std::mem::replace(&mut press.last, e.position);
        let by = Vec2::new(by.x.into(), by.y.into()) / height;
        match press.drag {
            Drag::Plan(level) => {
                if let Some(at) = self.plan_point(e.position, level) {
                    self.editor.pointer_move(at);
                }
            }
            drag => match (&mut self.viewport.walk, &mut self.viewport.orbit) {
                // The scene follows the hand, as if pulling it around.
                (Some(c), _) => {
                    c.yaw -= by.x * c.fov;
                    c.pitch = (c.pitch + by.y * c.fov).clamp(-1.5, 1.5);
                }
                (_, Some(o)) if drag == Drag::Pan => o.pan(by),
                (_, Some(o)) => o.turn(by.x * 4.0, -by.y * 3.0),
                _ => {}
            },
        }
        cx.notify();
    }

    fn model_up(&mut self, e: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = self.viewport.press.take() else { return };
        match press.drag {
            Drag::Plan(height) => match self.plan_point(e.position, height) {
                Some(at) => self.editor.pointer_up(at),
                None => {
                    self.editor.cancel();
                }
            },
            Drag::Look if !press.moved => {
                let here = |id: &Id| {
                    let f = self.editor.floor();
                    f.item(*id).is_some()
                        || f.wall(*id).is_some()
                        || f.room(*id).is_some()
                        || f.openings.iter().any(|o| o.id == *id)
                };
                let hit = self.viewport.pick(e.position).map(|(id, _)| id).filter(here);
                if e.modifiers.secondary(cx) {
                    hit.into_iter().for_each(|id| self.editor.toggle(id));
                    self.report(window, cx);
                    cx.notify();
                    return;
                }
                self.editor.select(hit);
                // Someone who walks opens doors by hand.
                if self.viewport.is_walking()
                    && let Some(id) = hit
                {
                    self.swing_door(id, cx);
                }
            }
            _ => {}
        }
        self.report(window, cx);
        cx.notify();
    }

    fn model_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let height = f32::from(self.viewport.bounds.size.height).max(1.0);
        let (lines, pan) = match e.delta {
            ScrollDelta::Lines(d) => (d.y, None),
            ScrollDelta::Pixels(d) if e.modifiers.secondary(cx) => (f32::from(d.y) / 28.0, None),
            ScrollDelta::Pixels(d) => {
                let d = Vec2::new(d.x.into(), d.y.into());
                (d.y / 60.0, Some(d / height))
            }
        };
        match (&mut self.viewport.walk, &mut self.viewport.orbit, pan) {
            (Some(c), _, _) => {
                c.eye += Vec3::new(c.yaw.sin(), 0.0, -c.yaw.cos()) * lines * 0.35;
            }
            (_, Some(o), Some(by)) => o.pan(by),
            (_, Some(o), None) => o.zoom(0.88f32.powf(lines)),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn model_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let this = cx.entity();
        let image = self.viewport.image.get();
        let walking = self.viewport.is_walking();
        let cursor = match &self.viewport.press {
            Some(Press { moved: true, .. }) => CursorStyle::ClosedHand,
            _ if !matches!(self.editor.tool, Tool::Select | Tool::Scale) => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        };
        let cameras = Segmented::new("camera", ["Orbit", "Walk"], walking as usize).on_select({
            let this = this.clone();
            move |i, window, cx| {
                this.update(cx, |this, cx| {
                    window.focus(&this.focus, cx);
                    this.in_3d = true;
                    this.set_walking(i == 1, cx);
                })
            }
        });
        let outlines = ToolButton::new("outlines", IconName::Box, "Outlines")
            .when(!walking, |b| b.shortcut("E"))
            .active(self.settings.outlines)
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.change_settings(|s| s.outlines = !s.outlines, window, cx);
            }));
        let realistic = ToolButton::new("realistic", IconName::Sun, "Realistic light")
            .shortcut("L")
            .active(self.settings.realistic)
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.change_settings(|s| s.realistic = !s.realistic, window, cx);
            }));
        let floating = || div().occlude().rounded(roomio_ui::chrome::RADIUS).bg(p.surface);
        div()
            .id("model")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(p.paper)
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::model_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::model_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::model_down))
            .on_scroll(cx.listener(|this, e, _, cx| this.model_scroll(e, cx)))
            .child(
                canvas(
                    {
                        let this = this.clone();
                        move |bounds, window, cx| {
                            if this.read(cx).viewport.bounds != bounds {
                                window.defer(cx, move |_, cx| {
                                    this.update(cx, |this, cx| {
                                        this.viewport.bounds = bounds;
                                        cx.notify();
                                    })
                                });
                            }
                        }
                    },
                    move |bounds, _, window, _| {
                        if let Some(image) = image {
                            frame::paint(image, bounds, window);
                        }
                        window.on_mouse_event({
                            let this = this.clone();
                            move |e: &MouseMoveEvent, phase, _, cx| {
                                if phase.bubble() {
                                    this.update(cx, |this, cx| this.model_move(e, cx));
                                }
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                            if phase.bubble() {
                                this.update(cx, |this, cx| this.model_up(e, window, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(space::M)
                    .right(space::M)
                    .flex()
                    .items_center()
                    .gap(space::S)
                    .child(floating().child(realistic))
                    .child(floating().child(outlines))
                    .child(floating().child(cameras)),
            )
            .when_some(self.viewport.problem.clone(), |d, problem| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(space::XL)
                        .child(hint(problem, cx)),
                )
            })
    }
}
