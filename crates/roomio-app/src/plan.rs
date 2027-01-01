//! The 2D plan as a list of shapes in window pixels, and painting that list.

use crate::editor::{Editor, Tool};
use gpui::{
    App, Bounds, ContentMask, FontWeight, Hsla, PathBuilder, Pixels, TextAlign, TextRun, Window,
    fill, font, point, px, size,
};
use roomio_core::geom::{self, Pt, pt};
use roomio_core::{Id, Item, Opening, OpeningKind, UnitSystem, Wall};
use roomio_ui::{Palette, text};

pub enum Shape {
    Fill(Vec<Pt>, Hsla),
    Line {
        points: Vec<Pt>,
        closed: bool,
        width: f32,
        color: Hsla,
        dashed: bool,
    },
    Dot {
        at: Pt,
        radius: f64,
        fill: Hsla,
        line: Hsla,
    },
    /// Centred text, on a pill if `back` is set.
    Text {
        at: Pt,
        text: String,
        color: Hsla,
        size: Pixels,
        bold: bool,
        back: Option<Hsla>,
    },
}

struct Drawing<'a> {
    editor: &'a Editor,
    p: Palette,
    shapes: Vec<Shape>,
}

/// Everything visible on the plan, back to front.
pub fn draw(editor: &Editor, palette: Palette) -> Vec<Shape> {
    let mut d = Drawing { editor, p: palette, shapes: Vec::new() };
    d.grid();
    d.rooms();
    d.walls();
    d.openings();
    d.items();
    d.labels();
    d.selection();
    d.hints();
    d.shapes
}

impl Drawing<'_> {
    fn at(&self, p: Pt) -> Pt {
        self.editor.view.to_screen(p)
    }
    fn all(&self, points: &[Pt]) -> Vec<Pt> {
        points.iter().map(|p| self.at(*p)).collect()
    }
    fn units(&self) -> UnitSystem {
        self.editor.project().units
    }
    fn line(&mut self, a: Pt, b: Pt, width: f32, color: Hsla) {
        self.shapes.push(Shape::Line {
            points: vec![a, b],
            closed: false,
            width,
            color,
            dashed: false,
        });
    }
    fn outline(&mut self, points: Vec<Pt>, width: f32, color: Hsla) {
        self.shapes.push(Shape::Line { points, closed: true, width, color, dashed: false });
    }
    fn measure(&mut self, at: Pt, mm: f64) {
        self.shapes.push(Shape::Text {
            at,
            text: self.units().length(mm),
            color: self.p.ink,
            size: text::LABEL,
            bold: false,
            back: Some(self.p.surface),
        });
    }

    fn grid(&mut self) {
        let view = self.editor.view;
        let unit = match self.units() {
            UnitSystem::Metric => 1000.0,
            UnitSystem::Imperial => 304.8,
        };
        let multiples: &[f64] = match self.units() {
            UnitSystem::Metric => &[0.1, 0.5, 1.0, 5.0, 10.0, 50.0],
            UnitSystem::Imperial => &[0.25, 1.0, 5.0, 10.0, 50.0, 100.0],
        };
        let steps = multiples.iter().map(|m| m * unit);
        let mut steps = steps.skip_while(|s| s * view.scale < 12.0);
        let (Some(minor), major) = (steps.next(), steps.next()) else { return };
        let (lo, hi) = (view.to_plan(pt(0.0, 0.0)), view.to_plan(view.size));
        for (step, color) in [(Some(minor), self.p.grid), (major, self.p.grid_major)] {
            let Some(step) = step else { continue };
            let lines = |lo: f64, hi: f64| {
                ((lo / step).ceil() as i64..=(hi / step).floor() as i64)
                    .map(move |i| i as f64 * step)
            };
            for x in lines(lo.x, hi.x) {
                let x = view.to_screen(pt(x, 0.0)).x;
                self.line(pt(x, 0.0), pt(x, view.size.y), 1.0, color);
            }
            for y in lines(lo.y, hi.y) {
                let y = view.to_screen(pt(0.0, y)).y;
                self.line(pt(0.0, y), pt(view.size.x, y), 1.0, color);
            }
        }
    }

    fn rooms(&mut self) {
        for room in &self.editor.layout().rooms {
            let selected = self.editor.selection == Some(room.id);
            let mut color = if selected { self.p.room_selected } else { self.p.room };
            if self.editor.floor().underlay.is_some() {
                color.a *= 0.4; // keep the drawing underneath visible
            }
            self.shapes.push(Shape::Fill(self.all(&room.outline), color));
            self.patches(room, color.a);
            for hole in &room.holes {
                self.shapes.push(Shape::Fill(self.all(hole), self.p.paper));
            }
        }
    }

    fn patches(&mut self, shape: &roomio_core::RoomShape, alpha: f32) {
        let Some(room) = self.editor.floor().room(shape.id) else { return };
        for surface in shape.surfaces(room) {
            let Some(id) = surface.patch else { continue };
            let (mut color, line) = match self.editor.selection == Some(id) {
                true => (self.p.room_selected, self.p.accent_line),
                false => (self.p.sunken, self.p.furniture_line),
            };
            color.a *= alpha;
            for (outline, _) in &surface.shapes {
                let points = self.all(outline);
                self.shapes.push(Shape::Fill(points.clone(), color));
                self.outline(points, 1.0, line);
            }
        }
    }

    fn walls(&mut self) {
        for piece in &self.editor.layout().pieces {
            let low = self.editor.floor().wall(piece.wall).is_some_and(|w| w.height.is_some());
            let color = match (self.editor.selection == Some(piece.wall), low) {
                (true, _) => self.p.accent_line,
                (false, true) => self.p.ink_soft,
                (false, false) => self.p.wall,
            };
            let points = self.all(&piece.outline);
            self.shapes.push(Shape::Fill(points.clone(), color));
            // Hides the hairline between neighbouring pieces.
            self.outline(points, 0.75, color);
        }
    }

    fn openings(&mut self) {
        for o in &self.editor.floor().openings {
            if let Some(wall) = self.editor.floor().wall(o.wall) {
                self.opening(o, wall, self.editor.selection == Some(o.id));
            }
        }
    }

    fn opening(&mut self, o: &Opening, wall: &Wall, selected: bool) {
        let (dir, n) = (wall.dir(), wall.dir().perp());
        let (a, b) = (wall.at(o.offset - o.width / 2.0), wall.at(o.offset + o.width / 2.0));
        let t = n * (wall.thickness / 2.0);
        let color = if selected { self.p.accent_line } else { self.p.wall };
        // Slightly wider than the wall, to cover its antialiased edge.
        let over = t + n * (1.0 / self.editor.view.scale);
        let gap = self.all(&[a - over, b - over, b + over, a + over]);
        self.shapes.push(Shape::Fill(gap, self.p.room));
        for end in [a, b] {
            self.line(self.at(end - t), self.at(end + t), 1.0, color);
        }
        match o.kind {
            OpeningKind::Window => {
                let pane = t * 0.35;
                let glass = self.all(&[a - pane, b - pane, b + pane, a + pane]);
                self.shapes.push(Shape::Fill(glass, self.p.glass));
                for side in [t, -t] {
                    self.line(self.at(a + side), self.at(b + side), 1.0, color);
                }
            }
            OpeningKind::Opening => {
                for side in [t, -t] {
                    self.shapes.push(Shape::Line {
                        points: self.all(&[a + side, b + side]),
                        closed: false,
                        width: 1.0,
                        color,
                        dashed: true,
                    });
                }
            }
            OpeningKind::Door => {
                let (hinge, along) = if o.flip_hinge { (b, -dir) } else { (a, dir) };
                let out = if o.flip_side { -n } else { n };
                let hinge = hinge + out * (wall.thickness / 2.0);
                let swing: Vec<Pt> = (0..=16)
                    .map(|i| {
                        let (s, c) = (i as f64 / 16.0 * std::f64::consts::FRAC_PI_2).sin_cos();
                        self.at(hinge + (out * c + along * s) * o.width)
                    })
                    .collect();
                // The arc of a closed door still shows which way it opens.
                let leaf = if o.closed { swing[swing.len() - 1] } else { swing[0] };
                self.line(self.at(hinge), leaf, 2.0, color);
                self.shapes.push(Shape::Line {
                    points: swing,
                    closed: false,
                    width: 1.0,
                    color: if selected { color } else { self.p.furniture_line },
                    dashed: false,
                });
            }
        }
    }

    fn items(&mut self) {
        let project = self.editor.project();
        // What hangs is above everything else.
        let items = &self.editor.floor().items;
        let (hanging, standing): (Vec<_>, Vec<_>) = items.iter().partition(|i| project.hangs(i));
        for item in standing.into_iter().chain(hanging) {
            let selected = self.editor.selection == Some(item.id);
            let outline = self.all(&item.footprint());
            let line = if selected { self.p.accent_line } else { self.p.furniture_line };
            if project.light(item).is_some() {
                self.lamp(item, line, selected);
                continue;
            }
            self.shapes.push(Shape::Fill(outline.clone(), self.p.furniture));
            self.outline(outline, if selected { 2.0 } else { 1.0 }, line);
            // A strip along the back shows which way it faces.
            let (w, d) = (item.size[0] / 2.0, item.size[1]);
            let strip = (-d / 2.0) + (d * 0.16).min(120.0);
            let ends = [pt(-w, strip), pt(w, strip)].map(|p| item.at + p.rotated(item.rotation));
            self.line(self.at(ends[0]), self.at(ends[1]), 1.0, line);
            self.item_name(item);
        }
    }

    /// A circle with a cross, as on electricians' plans.
    fn lamp(&mut self, item: &Item, line: Hsla, selected: bool) {
        let (w, d) = (item.size[0] / 2.0, item.size[1] / 2.0);
        let on = |degrees: f64| {
            let (s, c) = degrees.to_radians().sin_cos();
            item.at + pt(c * w, s * d).rotated(item.rotation)
        };
        let circle: Vec<Pt> = (0..36).map(|i| on(i as f64 * 10.0)).collect();
        let circle = self.all(&circle);
        self.shapes.push(Shape::Fill(circle.clone(), self.p.furniture));
        self.outline(circle, if selected { 2.0 } else { 1.0 }, line);
        for a in [45.0, 135.0] {
            self.line(self.at(on(a)), self.at(on(a + 180.0)), 1.0, line);
        }
        self.item_name(item);
    }

    fn item_name(&mut self, item: &Item) {
        let width = item.size[0].max(item.size[1]) * self.editor.view.scale;
        if width > item.name.chars().count() as f64 * 6.5 {
            self.shapes.push(Shape::Text {
                at: self.at(item.at),
                text: item.name.clone(),
                color: self.p.ink_soft,
                size: text::LABEL,
                bold: false,
                back: None,
            });
        }
    }

    fn labels(&mut self) {
        let layout = self.editor.layout();
        for room in &layout.rooms {
            let extent = room.extent() * self.editor.view.scale;
            if extent.x < 70.0 || extent.y < 44.0 {
                continue;
            }
            let name = self.editor.floor().room(room.id).map(|r| r.name.clone());
            let at = self.label_spot(room);
            self.shapes.push(Shape::Text {
                at: at - pt(0.0, 9.0),
                text: name.unwrap_or_default(),
                color: self.p.ink,
                size: text::BODY,
                bold: true,
                back: None,
            });
            self.shapes.push(Shape::Text {
                at: at + pt(0.0, 9.0),
                text: self.units().area(room.area),
                color: self.p.ink_soft,
                size: text::LABEL,
                bold: false,
                back: None,
            });
        }
    }

    /// The middle of the room, or the next best place without furniture.
    fn label_spot(&self, room: &roomio_core::RoomShape) -> Pt {
        let extent = room.extent();
        let free = |p: Pt| {
            let reach = pt(44.0, 20.0) * (1.0 / self.editor.view.scale);
            let corners =
                [(-1., -1.), (0., -1.), (1., -1.), (-1., 1.), (0., 1.), (1., 1.), (0., 0.)]
                    .map(|(x, y)| p + pt(reach.x * x, reach.y * y));
            corners.iter().all(|c| {
                room.contains(*c)
                    && !self.editor.floor().items.iter().any(|i| geom::contains(&i.footprint(), *c))
            })
        };
        let spots = [(0.0, 0.0), (0.0, 0.25), (0.0, -0.25), (0.25, 0.0), (-0.25, 0.0)]
            .into_iter()
            .chain([(0.0, 0.38), (0.0, -0.38), (0.3, 0.3), (-0.3, 0.3), (0.3, -0.3), (-0.3, -0.3)]);
        let spot = spots
            .map(|(x, y)| room.center + pt(extent.x * x, extent.y * y))
            .find(|p| free(*p))
            .unwrap_or(room.center);
        self.at(spot)
    }

    fn room_measures(&mut self, id: Id) {
        let layout = self.editor.layout();
        let Some(room) = layout.room(id) else { return };
        self.ring_measures(&room.outline);
    }

    /// The length of each side, written inside.
    fn ring_measures(&mut self, ring: &[Pt]) {
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if a.dist(b) * self.editor.view.scale > 48.0 {
                let inward = (b - a).unit().perp();
                let at = self.at(a.lerp(b, 0.5)) + pt(inward.x * 30.0, inward.y * 14.0);
                self.measure(at, a.dist(b));
            }
        }
    }

    fn selection(&mut self) {
        let editor = self.editor;
        let Some(id) = editor.selection else { return };
        let floor = editor.floor();
        if floor.room(id).is_some() {
            self.room_measures(id);
        } else if floor.patch(id).is_some() {
            let layout = editor.layout();
            let rooms = floor.rooms.iter().filter_map(|r| Some((layout.room(r.id)?, r)));
            let surfaces = rooms.flat_map(|(shape, room)| shape.surfaces(room));
            for surface in surfaces.filter(|s| s.patch == Some(id)) {
                surface.shapes.iter().for_each(|(outline, _)| self.ring_measures(outline));
            }
        } else if let Some(wall) = floor.wall(id) {
            let layout = editor.layout();
            let faces =
                layout.pieces.iter().filter(|p| p.wall == id).flat_map(|p| [p.left, p.right]);
            let mut rooms: Vec<Id> = faces.filter_map(|f| f.room).collect();
            rooms.sort_unstable();
            rooms.dedup();
            rooms.into_iter().for_each(|r| self.room_measures(r));
            for end in [wall.a, wall.b] {
                let at = self.at(end);
                self.shapes.push(Shape::Dot {
                    at,
                    radius: 5.0,
                    fill: self.p.surface,
                    line: self.p.accent_line,
                });
            }
        } else if let Some(o) = floor.opening(id) {
            let Some(wall) = floor.wall(o.wall) else { return };
            let out = wall.dir().perp() * if o.flip_side { 1.0 } else { -1.0 };
            let off = out * (wall.thickness / 2.0 * editor.view.scale + 14.0);
            let (from, to) = (o.offset - o.width / 2.0, o.offset + o.width / 2.0);
            for (a, b) in [(0.0, from), (from, to), (to, wall.len())] {
                let (p, q) = (self.at(wall.at(a)) + off, self.at(wall.at(b)) + off);
                self.line(p, q, 1.0, self.p.accent_line);
                for end in [p, q] {
                    self.line(end - out * 4.0, end + out * 4.0, 1.0, self.p.accent_line);
                }
                if p.dist(q) > 44.0 {
                    self.measure(p.lerp(q, 0.5), b - a);
                }
            }
        } else if let Some(item) = floor.item(id) {
            let handle = self.at(editor.handle(item));
            let edge = self.at(item.at + pt(0.0, item.size[1] / 2.0).rotated(item.rotation));
            self.line(edge, handle, 1.0, self.p.accent_line);
            self.shapes.push(Shape::Dot {
                at: handle,
                radius: 5.5,
                fill: self.p.surface,
                line: self.p.accent_line,
            });
        }
    }

    /// Guides and measurements for what is being drawn.
    fn hints(&mut self) {
        let Some(snap) = &self.editor.snap else { return };
        for (a, b) in &snap.guides {
            self.shapes.push(Shape::Line {
                points: self.all(&[*a, *b]),
                closed: false,
                width: 1.0,
                color: self.p.accent_line,
                dashed: true,
            });
        }
        let at = self.at(snap.at);
        self.shapes.push(Shape::Dot {
            at,
            radius: if snap.on_corner { 6.0 } else { 4.0 },
            fill: self.p.accent,
            line: self.p.on_accent,
        });
        let Some(start) = self.editor.start else { return };
        if self.editor.tool == Tool::Scale {
            let from = self.at(start);
            self.line(from, at, 2.0, self.p.accent_line);
            let (fill, line) = (self.p.accent, self.p.on_accent);
            self.shapes.push(Shape::Dot { at: from, radius: 4.0, fill, line });
        }
        let v = snap.at - start;
        let typed = &self.editor.typed;
        let label = match self.editor.tool {
            _ if !typed.is_empty() => format!("{typed}▏"),
            Tool::Wall | Tool::Scale => self.units().length(v.len()),
            _ => {
                let room = self.editor.tool == Tool::Room;
                let walls = if room { roomio_core::WALL_THICKNESS } else { 0.0 };
                let inside = |v: f64| (v.abs() - walls).max(0.0);
                let units = self.units();
                format!("{} × {}", units.length(inside(v.x)), units.length(inside(v.y)))
            }
        };
        self.shapes.push(Shape::Text {
            at: at + pt(0.0, 26.0),
            text: label,
            color: self.p.on_accent,
            size: text::LABEL,
            bold: true,
            back: Some(self.p.accent),
        });
    }
}

/// The plan image, in window pixels relative to the plan.
pub struct Under {
    pub image: std::sync::Arc<gpui::RenderImage>,
    pub at: Pt,
    pub size: Pt,
    pub opacity: f64,
}

/// Paints shapes inside `bounds`.
pub fn paint(
    shapes: &[Shape],
    under: Option<Under>,
    paper: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    window.paint_quad(fill(bounds, paper));
    let place = |p: Pt| bounds.origin + point(px(p.x as f32), px(p.y as f32));
    let mask = ContentMask { bounds };
    window.with_content_mask(Some(mask), |window| {
        if let Some(u) = under {
            let extent = size(px(u.size.x as f32), px(u.size.y as f32));
            let area = Bounds::new(place(u.at), extent);
            crate::frame::paint(u.image, area, window);
            // Fading the image towards the paper is the same as transparency.
            let veil = Hsla { a: paper.a * (1.0 - u.opacity as f32), ..paper };
            window.paint_quad(fill(area, veil));
        }
        for shape in shapes {
            match shape {
                Shape::Fill(points, color) => {
                    let points: Vec<_> = points.iter().map(|p| place(*p)).collect();
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&points, true);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, *color);
                    }
                }
                Shape::Line { points, closed, width, color, dashed } => {
                    // Straight hairlines are crisper, and cheaper, as quads.
                    if let ([a, b], 1.0, false) = (&points[..], *width, *dashed)
                        && ((a.x - b.x).abs() < 0.01 || (a.y - b.y).abs() < 0.01)
                    {
                        let lo = place(pt(a.x.min(b.x).round(), a.y.min(b.y).round()));
                        let extent = size(
                            px((a.x - b.x).abs().max(1.0) as f32),
                            px((a.y - b.y).abs().max(1.0) as f32),
                        );
                        window.paint_quad(fill(Bounds::new(lo, extent), *color));
                        continue;
                    }
                    let points: Vec<_> = points.iter().map(|p| place(*p)).collect();
                    let mut path = PathBuilder::stroke(px(*width));
                    if *dashed {
                        path = path.dash_array(&[px(4.0), px(4.0)]);
                    }
                    path.add_polygon(&points, *closed);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, *color);
                    }
                }
                Shape::Dot { at, radius, fill: inside, line } => {
                    let r = point(px(*radius as f32), px(*radius as f32));
                    let corner = place(*at) - r;
                    let b = Bounds::new(corner, size(r.x * 2.0, r.y * 2.0));
                    let quad = fill(b, *inside)
                        .corner_radii(r.x)
                        .border_widths(px(1.5))
                        .border_color(*line);
                    window.paint_quad(quad);
                }
                Shape::Text { at, text, color, size: font_size, bold, back } => {
                    let mut face = font(gpui_component::Theme::global(cx).font_family.clone());
                    if *bold {
                        face.weight = FontWeight::MEDIUM;
                    }
                    let run = TextRun {
                        len: text.len(),
                        font: face,
                        color: *color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window.text_system().shape_line(
                        text.clone().into(),
                        *font_size,
                        &[run],
                        None,
                    );
                    let height = *font_size * 1.4;
                    let corner = place(*at) - point(line.width() / 2.0, height / 2.0);
                    if let Some(back) = back {
                        let pad = point(px(5.0), px(2.0));
                        let extent = size(line.width() + pad.x * 2.0, height + pad.y * 2.0);
                        let pill = Bounds::new(corner - pad, extent);
                        window.paint_quad(fill(pill, *back).corner_radii(px(4.0)));
                    }
                    let _ = line.paint(corner, height, TextAlign::Left, None, window, cx);
                }
            }
        }
    });
}
