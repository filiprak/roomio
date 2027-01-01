//! Builds the 3D shell of a floor from its plan: floors, ceilings, walls with
//! holes for openings, doors and windows.
//!
//! Output is in metres, y up; plan (x, y) becomes (x, z). Texture coordinates
//! are metres too, so materials decide how often they repeat.

use crate::geom::{self, Pt, pt};
use crate::layout::{Face, Piece};
use crate::{Floor, Id, Layout, Opening, OpeningKind, Project, Wall};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Triangles, counter-clockwise seen from the front.
    pub indices: Vec<u32>,
}

/// What a surface is, for deciding how to show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Floor,
    Wall,
    Ceiling,
    /// Frames and door leaves.
    Joinery,
    Glass,
}

/// All surfaces of one object that share a material.
#[derive(Debug, Clone)]
pub struct Part {
    pub object: Id,
    pub role: Role,
    /// Key of a [`crate::Material`].
    pub material: String,
    pub mesh: Mesh,
}

const HANDLE: &str = "black-metal";

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// Plan position and height to model space, still in millimetres.
fn lift(p: Pt, h: f64) -> V3 {
    [p.x, h, p.y]
}
fn flat(p: Pt) -> V3 {
    [p.x, 0.0, p.y]
}

impl Mesh {
    /// Adds a flat polygon fan facing `normal`, whichever way it is wound.
    fn face(&mut self, corners: &[V3], normal: V3, uv: impl Fn(V3) -> [f64; 2]) {
        let first = self.positions.len() as u32;
        let turn = dot(cross(sub(corners[1], corners[0]), sub(corners[2], corners[0])), normal);
        for c in corners {
            self.positions.push(c.map(|v| (v / 1000.0) as f32));
            self.normals.push(normal.map(|v| v as f32));
            self.uvs.push(uv(*c).map(|v| (v / 1000.0) as f32));
        }
        for i in 1..corners.len() as u32 - 1 {
            let (b, c) = if turn > 0.0 { (i, i + 1) } else { (i + 1, i) };
            self.indices.extend([first, first + b, first + c]);
        }
    }

    /// Adds a box given its centre, three perpendicular unit axes and half sizes.
    fn cuboid(&mut self, center: V3, axes: [V3; 3], half: V3) {
        self.cuboid_with(center, axes, half, |p, j, k| {
            [dot(sub(p, center), axes[j]), dot(sub(p, center), axes[k])]
        });
    }

    /// The same with texture coordinates from a point and the two axes that
    /// its face lies along.
    fn cuboid_with(
        &mut self,
        center: V3,
        axes: [V3; 3],
        half: V3,
        uv: impl Fn(V3, usize, usize) -> [f64; 2],
    ) {
        let at = |s: [f64; 3]| {
            let mut p = center;
            for (axis, (h, s)) in axes.iter().zip(half.iter().zip(s)) {
                (0..3).for_each(|i| p[i] += axis[i] * h * s);
            }
            p
        };
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            for side in [-1.0, 1.0] {
                let corners = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(u, v)| {
                    let mut s = [0.0; 3];
                    (s[i], s[j], s[k]) = (side, u, v);
                    at(s)
                });
                self.face(&corners, axes[i].map(|v| v * side), |p| uv(p, j, k));
            }
        }
    }

    /// A box of the given width, height and depth in millimetres, standing
    /// centred on the origin.
    pub fn block(size: [f64; 3]) -> Self {
        let mut mesh = Self::default();
        mesh.cuboid(
            [0.0, size[1] / 2.0, 0.0],
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            size.map(|v| v / 2.0),
        );
        mesh
    }
}

#[derive(Default)]
struct Builder {
    parts: BTreeMap<(Id, Role, String), Mesh>,
}

impl Builder {
    fn part(&mut self, object: Id, role: Role, material: &str) -> &mut Mesh {
        self.parts.entry((object, role, material.to_string())).or_default()
    }

    fn slab(
        &mut self,
        object: Id,
        role: Role,
        material: &str,
        ring: &[Pt],
        holes: &[Vec<Pt>],
        h: f64,
        up: bool,
    ) {
        let normal = [0.0, if up { 1.0 } else { -1.0 }, 0.0];
        let mesh = self.part(object, role, material);
        for t in geom::triangulate(ring, holes) {
            mesh.face(&t.map(|p| lift(p, h)), normal, |p| [p[0], p[2]]);
        }
    }
}

/// The shell of one floor, with its own floor surface at height 0.
pub fn floor_parts(project: &Project, floor: &Floor, layout: &Layout) -> Vec<Part> {
    let mut b = Builder::default();
    for shape in &layout.rooms {
        let Some(room) = floor.room(shape.id) else { continue };
        let (outline, holes) = (&shape.outline, &shape.holes);
        for s in shape.surfaces(room) {
            let object = s.patch.unwrap_or(room.id);
            for (outline, holes) in &s.shapes {
                b.slab(object, Role::Floor, &s.material, outline, holes, 0.0, true);
            }
        }
        b.slab(room.id, Role::Ceiling, &room.ceiling_material, outline, holes, floor.height, false);
        let over = floor.height + Project::SLAB;
        b.slab(room.id, Role::Ceiling, &project.facade, outline, holes, over, true);
    }
    let finish = |face: &Face| {
        let room = face.room.and_then(|id| floor.room(id));
        room.map_or(project.facade.as_str(), |r| &r.wall_material)
    };
    for piece in &layout.pieces {
        let Some(wall) = floor.wall(piece.wall) else { continue };
        let openings: Vec<&Opening> = floor.openings.iter().filter(|o| o.wall == wall.id).collect();
        let height = wall.height.unwrap_or(floor.height);
        let n = wall.dir().perp();
        for (face, n) in [(&piece.left, n), (&piece.right, -n)] {
            let mesh = b.part(wall.id, Role::Wall, finish(face));
            wall_face(mesh, wall, face, n, height, &openings);
        }
        b.slab(wall.id, Role::Wall, &project.facade, &piece.outline, &[], height, true);
        ends(b.part(wall.id, Role::Wall, &project.facade), piece, wall, height);
        // The slab above, without which the sun would shine in over the walls.
        let (low, high) = (floor.height, floor.height + Project::SLAB);
        b.slab(wall.id, Role::Ceiling, &project.facade, &piece.outline, &[], high, true);
        let edge = b.part(wall.id, Role::Ceiling, &project.facade);
        for (face, n) in [(&piece.left, n), (&piece.right, -n)] {
            if face.room.is_none() && face.a.dist(face.b) > 0.1 {
                let c = [(face.a, low), (face.b, low), (face.b, high), (face.a, high)];
                edge.face(&c.map(|(p, h)| lift(p, h)), flat(n), |c| [c[0] + c[2], -c[1]]);
            }
        }
    }
    for o in &floor.openings {
        if let Some(wall) = floor.wall(o.wall) {
            // The threshold continues the floor of whichever room is there.
            let pieces = layout.pieces.iter().filter(|p| p.wall == wall.id);
            let here = pieces.filter(|p| p.from <= o.offset && o.offset <= p.to);
            let room = here.flat_map(|p| [p.left.room, p.right.room]).flatten().next();
            let under = room.and_then(|id| floor.room(id)).map(|r| r.floor_material.as_str());
            opening(&mut b, o, wall, under.unwrap_or("concrete"));
        }
    }
    b.parts
        .into_iter()
        .filter(|(_, mesh)| !mesh.indices.is_empty())
        .map(|((object, role, material), mesh)| Part { object, role, material, mesh })
        .collect()
}

/// One side of a wall, leaving out the openings.
fn wall_face(mesh: &mut Mesh, wall: &Wall, face: &Face, n: Pt, height: f64, openings: &[&Opening]) {
    let dir = wall.dir();
    let along = |p: Pt| (p - wall.a).dot(dir);
    let (start, end) = (along(face.a), along(face.b));
    if end - start < 0.1 {
        return;
    }
    let mut holes: Vec<(f64, f64, f64, f64)> = openings
        .iter()
        .map(|o| {
            let (from, to) = (o.offset - o.width / 2.0, o.offset + o.width / 2.0);
            (from.max(start), to.min(end), o.sill, (o.sill + o.height).min(height))
        })
        .filter(|(from, to, ..)| to - from > 0.1)
        .collect();
    holes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut quad = |from: f64, to: f64, low: f64, high: f64| {
        if to - from > 0.01 && high - low > 0.01 {
            let base = face.a - dir * start;
            let (p, q) = (base + dir * from, base + dir * to);
            let corners = [lift(p, low), lift(q, low), lift(q, high), lift(p, high)];
            mesh.face(&corners, flat(n), |c| [along(pt(c[0], c[2])), -c[1]]);
        }
    };
    let mut at = start;
    for (from, to, low, high) in holes {
        quad(at, from, 0.0, height);
        quad(from, to, 0.0, low);
        quad(from, to, high, height);
        at = to;
    }
    quad(at, end, 0.0, height);
}

/// Closes both ends of a piece. Most are hidden inside a neighbouring wall, but
/// free ends and changes in thickness or height show.
fn ends(mesh: &mut Mesh, piece: &Piece, wall: &Wall, height: f64) {
    let o = &piece.outline;
    for (node, left, right, n) in [(o[0], o[1], o[5], -wall.dir()), (o[3], o[2], o[4], wall.dir())]
    {
        for (p, q) in [(left, node), (node, right)] {
            if p.dist(q) > 0.1 {
                let corners = [lift(p, 0.0), lift(q, 0.0), lift(q, height), lift(p, height)];
                mesh.face(&corners, flat(n), |c| [(pt(c[0], c[2]) - node).dot(n.perp()), -c[1]]);
            }
        }
    }
}

fn opening(b: &mut Builder, o: &Opening, wall: &Wall, threshold: &str) {
    let (dir, n) = (wall.dir(), wall.dir().perp());
    let t = n * (wall.thickness / 2.0);
    let (p, q) = (wall.at(o.offset - o.width / 2.0), wall.at(o.offset + o.width / 2.0));
    let (low, high) = (o.sill, o.sill + o.height);
    let plain = |c: V3| [pt(c[0], c[2]).dot(dir), c[1] + pt(c[0], c[2]).dot(n)];

    // The cut through the wall.
    let reveal = b.part(o.id, Role::Wall, "plaster");
    for (end, normal) in [(p, dir), (q, -dir)] {
        let corners =
            [lift(end - t, low), lift(end + t, low), lift(end + t, high), lift(end - t, high)];
        reveal.face(&corners, flat(normal), plain);
    }
    let level = |h: f64| [lift(p - t, h), lift(q - t, h), lift(q + t, h), lift(p + t, h)];
    reveal.face(&level(high), [0.0, -1.0, 0.0], plain);
    if low > 1.0 {
        reveal.face(&level(low), [0.0, 1.0, 0.0], plain);
    } else {
        let mesh = b.part(o.id, Role::Floor, threshold);
        mesh.face(&level(low), [0.0, 1.0, 0.0], |c| [c[0], c[2]]);
    }

    let axes = [flat(dir), [0.0, 1.0, 0.0], flat(n)];
    let middle = wall.at(o.offset);
    // A bar of the frame: position along and up from the lower middle.
    let bar = |along: f64, up: f64, w: f64, h: f64, d: f64| {
        (lift(middle + dir * along, low + up), [w / 2.0, h / 2.0, d / 2.0])
    };
    let (w, h) = (o.width, o.height);
    let finish = o.frame.as_deref().unwrap_or(Opening::FINISH);
    match o.kind {
        OpeningKind::Opening => {}
        OpeningKind::Window => {
            const BAR: f64 = 60.0;
            let depth = 70.0f64.min(wall.thickness);
            let side = (w - BAR) / 2.0;
            let mut bars = vec![
                bar(-side, h / 2.0, BAR, h, depth),
                bar(side, h / 2.0, BAR, h, depth),
                bar(0.0, BAR / 2.0, w, BAR, depth),
                bar(0.0, h - BAR / 2.0, w, BAR, depth),
            ];
            let sashes = (w / 900.0).ceil() as i32;
            for i in 1..sashes {
                let x = -w / 2.0 + w * i as f64 / sashes as f64;
                bars.push(bar(x, h / 2.0, BAR, h, depth * 0.9));
            }
            let frame = b.part(o.id, Role::Joinery, finish);
            bars.into_iter().for_each(|(c, half)| frame.cuboid(c, axes, half));
            let (c, half) = bar(0.0, h / 2.0, w - BAR, h - BAR, 6.0);
            b.part(o.id, Role::Glass, Opening::FINISH).cuboid(c, axes, half);
        }
        OpeningKind::Door => {
            const BAR: f64 = 65.0;
            let depth = wall.thickness + 24.0;
            let side = (w - BAR) / 2.0;
            let frame = b.part(o.id, Role::Joinery, finish);
            for (c, half) in [
                bar(-side, h / 2.0, BAR, h, depth),
                bar(side, h / 2.0, BAR, h, depth),
                bar(0.0, h - BAR / 2.0, w, BAR, depth),
            ] {
                frame.cuboid(c, axes, half);
            }
            let (hinge, along) = if o.flip_hinge { (q, -dir) } else { (p, dir) };
            let out = if o.flip_side { -n } else { n };
            let tall = h > 1300.0;
            if tall {
                let metal = b.part(o.id, Role::Joinery, HANDLE);
                let on_frame = hinge + along * (BAR - 10.0) + out * (depth / 2.0 + 6.0);
                for up in [0.15, 0.59, 0.85] {
                    metal.cuboid(lift(on_frame, h * up), axes, [8.0, 33.0, 8.0]);
                }
            }
            // An open leaf turns about the face of the wall; a closed one lies
            // within the depth of the frame.
            let (angle, depth) = if o.closed { (0f64, -10.0) } else { (82.0, 0.0) };
            let hinge = hinge + along * BAR + out * (wall.thickness / 2.0 + depth);
            let (s, c) = angle.to_radians().sin_cos();
            let leaf = along * c + out * s;
            let across = leaf.perp();
            let (lw, lh) = (w - 2.0 * BAR, h - BAR - 8.0);
            let axes = [flat(leaf), [0.0, 1.0, 0.0], flat(across)];
            let at = |x: f64, up: f64, off: f64| lift(hinge + leaf * x + across * off, up);
            // The texture starts at the top of the edge with the handle.
            let uv = |p: V3, _, _| {
                let from = pt(p[0], p[2]) - hinge;
                [lw - from.dot(leaf) + from.dot(across), 8.0 + lh - p[1]]
            };
            let middle = at(lw / 2.0, 8.0 + lh / 2.0, 0.0);
            let half = [lw / 2.0, lh / 2.0, 20.0];
            let wood = o.leaf.as_deref().unwrap_or(Opening::FINISH);
            b.part(o.id, Role::Joinery, wood).cuboid_with(middle, axes, half, uv);
            if let Some(strip) = &o.strip {
                // Let into the leaf, and a hair thicker so that it shows.
                let middle = at(lw * 0.765, 8.0 + lh / 2.0, 0.0);
                let half = [lw * 0.035, lh / 2.0 + 0.5, 20.8];
                b.part(o.id, Role::Joinery, strip).cuboid(middle, axes, half);
            }
            if tall {
                let handle = b.part(o.id, Role::Joinery, HANDLE);
                let x = lw - 64.0;
                for side in [-1.0, 1.0] {
                    // Square plates for the lever and the lock.
                    for up in [1060.0, 982.0] {
                        handle.cuboid(at(x, up, side * 24.0), axes, [28.0, 28.0, 4.0]);
                    }
                    handle.cuboid(at(x, 1060.0, side * 42.0), axes, [9.0, 9.0, 16.0]);
                    handle.cuboid(at(x - 46.0, 1060.0, side * 58.0), axes, [60.0, 8.0, 7.0]);
                }
                let lock = b.part(o.id, Role::Joinery, "steel");
                for side in [-1.0, 1.0] {
                    lock.cuboid(at(x, 982.0, side * 28.0), axes, [3.0, 9.0, 0.8]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;

    fn area(mesh: &Mesh) -> f64 {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| mesh.positions[i as usize].map(f64::from));
                let n = cross(sub(b, a), sub(c, a));
                dot(n, n).sqrt() / 2.0
            })
            .sum()
    }

    /// Triangles must be wound to match their normals, or they get culled.
    fn check_winding(mesh: &Mesh) {
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize].map(f64::from));
            let n = mesh.normals[t[0] as usize].map(f64::from);
            assert!(dot(cross(sub(b, a), sub(c, a)), n) >= 0.0);
            assert!((dot(n, n) - 1.0).abs() < 1e-5);
        }
    }

    fn home() -> Project {
        let mut p = Project::new("Test");
        let points = vec![pt(0., 0.), pt(4000., 0.), pt(4000., 3000.), pt(0., 3000.)];
        let add =
            Command::AddRoom { floor: None, points, inside: true, name: None, thickness: None };
        p.apply(&[add]).unwrap();
        let open = |wall, kind| Command::AddOpening {
            wall,
            kind,
            offset: None,
            width: Some(1000.0),
            height: Some(1000.0),
            sill: None,
        };
        let (a, b) = (p.floors[0].walls[0].id, p.floors[0].walls[1].id);
        p.apply(&[open(a, OpeningKind::Door), open(b, OpeningKind::Window)]).unwrap();
        p
    }

    #[test]
    fn surfaces_have_the_right_areas() {
        let p = home();
        let f = &p.floors[0];
        let parts = floor_parts(&p, f, &Layout::of(f));
        parts.iter().for_each(|part| check_winding(&part.mesh));
        let room = f.rooms[0].id;
        let sum = |keep: &dyn Fn(&Part) -> bool| -> f64 {
            parts.iter().filter(|p| keep(p)).map(|p| area(&p.mesh)).sum()
        };
        assert!((sum(&|p| p.object == room && p.role == Role::Floor) - 12.0).abs() < 1e-4);
        assert!((sum(&|p| p.object == room && p.role == Role::Ceiling) - 24.0).abs() < 1e-4);
    }

    #[test]
    fn a_closed_door_fills_its_opening() {
        let mut p = home();
        // How far the door reaches out of the wall, which runs along x.
        let reach = |p: &Project| {
            let f = &p.floors[0];
            let door = f.openings[0].id;
            let parts = floor_parts(p, f, &Layout::of(f));
            let joinery = parts.iter().filter(|p| p.object == door && p.role == Role::Joinery);
            let zs = joinery.flat_map(|p| p.mesh.positions.iter().map(|v| v[2]));
            let (lo, hi) = zs.fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
            hi - lo
        };
        assert!(reach(&p) > 0.9);
        p.floors[0].openings[0].closed = true;
        for (hinge, side) in [(false, false), (true, false), (false, true), (true, true)] {
            p.floors[0].openings[0].flip_hinge = hinge;
            p.floors[0].openings[0].flip_side = side;
            assert!(reach(&p) < 0.25);
        }
    }

    #[test]
    fn doors_are_made_of_the_chosen_materials() {
        let mut p = home();
        let id = p.floors[0].openings[0].id;
        let set = serde_json::json!({
            "op": "update_opening", "id": id, "leaf": "oak", "strip": "steel", "frame": "concrete",
        });
        p.apply(&[serde_json::from_value(set).unwrap()]).unwrap();
        let f = &p.floors[0];
        let parts = floor_parts(&p, f, &Layout::of(f));
        let of_door = parts.iter().filter(|x| x.object == id && x.role == Role::Joinery);
        let used: Vec<&str> = of_door.clone().map(|x| x.material.as_str()).collect();
        assert_eq!(used, ["concrete", "oak", "steel"]);
        of_door.for_each(|x| check_winding(&x.mesh));
        // The texture is laid over the leaf from its corner.
        let mut joinery = parts.iter().filter(|x| x.object == id && x.role == Role::Joinery);
        let leaf = joinery.find(|x| x.material == "oak").unwrap();
        let widest = leaf.mesh.uvs.iter().map(|uv| uv[0]).fold(0.0, f32::max);
        assert!((widest - 0.89).abs() < 1e-3, "{widest}");
    }

    #[test]
    fn openings_are_cut_from_both_sides_of_the_wall() {
        let p = home();
        let f = &p.floors[0];
        let layout = Layout::of(f);
        let wall = &f.walls[0];
        let piece = layout.pieces.iter().find(|x| x.wall == wall.id).unwrap();
        let holes: Vec<_> = f.openings.iter().filter(|o| o.wall == wall.id).collect();
        for (face, n) in [(piece.left, wall.dir().perp()), (piece.right, -wall.dir().perp())] {
            let mut mesh = Mesh::default();
            wall_face(&mut mesh, wall, &face, n, 2600.0, &holes);
            check_winding(&mesh);
            let full = face.a.dist(face.b) * 2.6 / 1000.0;
            assert!((area(&mesh) - (full - 1.0)).abs() < 1e-4);
        }
    }
}
