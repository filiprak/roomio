//! Turns walls into shapes: mitred wall outlines and the rooms between them.
//!
//! Walls are split where they meet, which gives a planar graph. Walking along
//! the left side of its edges yields closed loops, and every loop that encloses
//! space is a room. Outlines and rooms share the same corner points, so rooms
//! end exactly where walls begin.

use crate::geom::{self, EPS, Pt};
use crate::model::{Floor, Id, Patch, Room, Wall};

/// A stretch of wall between two junctions.
#[derive(Debug, Clone)]
pub struct Piece {
    pub wall: Id,
    /// Start and end, as distances from the wall's `a` end.
    pub from: f64,
    pub to: f64,
    /// Outline on the plan, including the shared bits at the junctions.
    pub outline: Vec<Pt>,
    /// Both long faces, each running in the direction of the wall. `Left` is
    /// the side `dir.perp()` points to.
    pub left: Face,
    pub right: Face,
}

#[derive(Debug, Clone, Copy)]
pub struct Face {
    pub a: Pt,
    pub b: Pt,
    /// The room this face looks into; `None` is outdoors.
    pub room: Option<Id>,
}

/// The shape of a room, measured between wall surfaces.
#[derive(Debug, Clone)]
pub struct RoomShape {
    /// The [`crate::model::Room`] it belongs to; 0 until rooms are matched.
    pub id: Id,
    pub outline: Vec<Pt>,
    /// Free-standing structures inside the room.
    pub holes: Vec<Vec<Pt>>,
    /// Walls around and inside the room.
    pub walls: Vec<Id>,
    /// Net floor area in mm².
    pub area: f64,
    pub perimeter: f64,
    /// Where the label goes.
    pub center: Pt,
}

impl RoomShape {
    pub fn contains(&self, p: Pt) -> bool {
        geom::contains(&self.outline, p) && !self.holes.iter().any(|h| geom::contains(h, p))
    }
    /// Width and depth of the bounding box.
    pub fn extent(&self) -> Pt {
        geom::bounds(self.outline.iter().copied()).map_or(Pt::default(), |(lo, hi)| hi - lo)
    }
    pub fn is_rectangle(&self) -> bool {
        let e = self.extent();
        self.holes.is_empty() && (self.area - e.x * e.y).abs() < 1000.0
    }
}

/// The visible part of a room's floor that is made of one material.
#[derive(Debug, Clone)]
pub struct Surface {
    /// `None` is the floor around the patches.
    pub patch: Option<Id>,
    pub material: String,
    /// Each an outline with its holes.
    pub shapes: Vec<(Vec<Pt>, Vec<Vec<Pt>>)>,
}

impl Surface {
    /// In mm².
    pub fn area(&self) -> f64 {
        let ring = |r: &Vec<Pt>| geom::signed_area(r).abs();
        self.shapes.iter().map(|(o, holes)| ring(o) - holes.iter().map(ring).sum::<f64>()).sum()
    }
}

impl RoomShape {
    /// Splits the floor into what is made of the room's own material, which
    /// comes first, and its patches. They do not overlap.
    pub fn surfaces(&self, room: &Room) -> Vec<Surface> {
        let all = vec![(self.outline.clone(), self.holes.clone())];
        let mut surfaces = vec![Surface {
            patch: None,
            material: room.floor_material.clone(),
            shapes: all.clone(),
        }];
        for Patch { id, outline, material } in &room.patches {
            for s in &mut surfaces {
                s.shapes = geom::difference(&s.shapes, outline);
            }
            let shapes = geom::intersection(&all, outline);
            surfaces.push(Surface { patch: Some(*id), material: material.clone(), shapes });
        }
        surfaces
    }
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub pieces: Vec<Piece>,
    pub rooms: Vec<RoomShape>,
}

struct Edge {
    wall: usize,
    from: f64,
    to: f64,
    nodes: [usize; 2],
}

/// Half-edge `2e` runs along edge `e`, `2e + 1` runs back.
type Half = usize;

impl Layout {
    /// Shapes of a floor, matched to the rooms stored on it.
    pub fn of(floor: &Floor) -> Self {
        let mut layout = Self::of_walls(&floor.walls);
        for shape in &mut layout.rooms {
            // After a wall between two rooms is removed both anchors are inside;
            // the older room wins.
            shape.id = floor
                .rooms
                .iter()
                .filter(|r| shape.contains(r.anchor))
                .map(|r| r.id)
                .min()
                .unwrap_or(0);
        }
        let ids: Vec<Id> = layout.rooms.iter().map(|r| r.id).collect();
        for piece in &mut layout.pieces {
            for face in [&mut piece.left, &mut piece.right] {
                // Until now this held an index + 1 into `rooms`.
                face.room = face.room.map(|i| ids[i as usize - 1]).filter(|id| *id != 0);
            }
        }
        layout
    }

    pub fn room(&self, id: Id) -> Option<&RoomShape> {
        self.rooms.iter().find(|r| r.id == id)
    }

    pub fn room_at(&self, p: Pt) -> Option<&RoomShape> {
        self.rooms.iter().find(|r| r.contains(p))
    }

    fn of_walls(walls: &[Wall]) -> Self {
        let (nodes, edges) = split(walls);
        let half_count = edges.len() * 2;
        let origin = |h: Half| edges[h / 2].nodes[h % 2];
        let dir = |h: Half| {
            let d = walls[edges[h / 2].wall].dir();
            if h.is_multiple_of(2) { d } else { -d }
        };
        let half_width = |h: Half| walls[edges[h / 2].wall].thickness / 2.0;

        // Outgoing half-edges around each node, sorted by angle.
        let mut around: Vec<Vec<Half>> = vec![Vec::new(); nodes.len()];
        (0..half_count).for_each(|h| around[origin(h)].push(h));
        for list in &mut around {
            list.sort_by(|&g, &h| {
                let angle = |h| {
                    let d: Pt = dir(h);
                    d.y.atan2(d.x)
                };
                angle(g).total_cmp(&angle(h))
            });
        }

        // Where the left side of each half-edge starts, and the right side.
        let mut left_start = vec![Pt::default(); half_count];
        let mut right_start = vec![Pt::default(); half_count];
        // The half-edge that continues a walk arriving against `h`.
        let mut before = vec![0; half_count];
        for (n, list) in around.iter().enumerate() {
            for (i, &h) in list.iter().enumerate() {
                let g = list[(i + 1) % list.len()];
                let (l, r) = corner(
                    nodes[n],
                    (dir(h), half_width(h), edges[h / 2].to - edges[h / 2].from),
                    (dir(g), half_width(g), edges[g / 2].to - edges[g / 2].from),
                );
                left_start[h] = l;
                right_start[g] = r;
                before[g] = h;
            }
        }

        // Walk the loops.
        let mut loop_of = vec![usize::MAX; half_count];
        let mut loops: Vec<(Vec<Pt>, Vec<Id>)> = Vec::new();
        for start in 0..half_count {
            if loop_of[start] != usize::MAX {
                continue;
            }
            let mut ring: Vec<Pt> = Vec::new();
            let mut ids = Vec::new();
            let mut h = start;
            while loop_of[h] == usize::MAX {
                loop_of[h] = loops.len();
                for p in [left_start[h], right_start[h ^ 1]] {
                    if ring.last().is_none_or(|q| q.dist(p) > 0.01) {
                        ring.push(p);
                    }
                }
                ids.push(walls[edges[h / 2].wall].id);
                h = before[h ^ 1];
            }
            if ring.len() > 1 && ring[0].dist(ring[ring.len() - 1]) <= 0.01 {
                ring.pop();
            }
            ids.sort_unstable();
            ids.dedup();
            loops.push((simplify(ring), ids));
        }

        let mut rooms: Vec<RoomShape> = Vec::new();
        let mut room_of_loop = vec![None; loops.len()];
        for (i, (ring, ids)) in loops.iter().enumerate() {
            let area = geom::signed_area(ring);
            // Slivers between nearly coincident walls are not rooms.
            if area > 10_000.0 {
                room_of_loop[i] = Some(rooms.len());
                rooms.push(RoomShape {
                    id: 0,
                    outline: ring.clone(),
                    holes: Vec::new(),
                    walls: ids.clone(),
                    area,
                    perimeter: 0.0,
                    center: Pt::default(),
                });
            }
        }
        // Loops around the outside of a group of walls may stand in a room.
        for (i, (ring, ids)) in loops.iter().enumerate() {
            let area = geom::signed_area(ring);
            if area >= 0.0 {
                continue;
            }
            let home = (0..rooms.len())
                .filter(|&r| rooms[r].area > -area && geom::contains(&rooms[r].outline, ring[0]))
                .min_by(|&a, &b| {
                    let size = |r: usize| geom::signed_area(&rooms[r].outline);
                    size(a).total_cmp(&size(b))
                });
            if let Some(r) = home {
                rooms[r].area += area;
                rooms[r].holes.push(ring.clone());
                rooms[r].walls.extend(ids);
                room_of_loop[i] = Some(r);
            }
        }
        for room in &mut rooms {
            let length = |r: &Vec<Pt>| -> f64 {
                (0..r.len()).map(|i| r[i].dist(r[(i + 1) % r.len()])).sum()
            };
            room.perimeter = length(&room.outline) + room.holes.iter().map(length).sum::<f64>();
            room.center = geom::interior_point(&room.outline, &room.holes);
        }

        let room_index = |h: Half| room_of_loop[loop_of[h]].map(|r| r as Id + 1);
        let pieces = edges
            .iter()
            .enumerate()
            .map(|(e, edge)| {
                let (h, t) = (2 * e, 2 * e + 1);
                let outline = vec![
                    nodes[edge.nodes[0]],
                    left_start[h],
                    right_start[t],
                    nodes[edge.nodes[1]],
                    left_start[t],
                    right_start[h],
                ];
                Piece {
                    wall: walls[edge.wall].id,
                    from: edge.from,
                    to: edge.to,
                    outline,
                    left: Face { a: left_start[h], b: right_start[t], room: room_index(h) },
                    right: Face { a: right_start[h], b: left_start[t], room: room_index(t) },
                }
            })
            .collect();
        Self { pieces, rooms }
    }
}

/// Splits walls at every junction into graph nodes and edges.
fn split(walls: &[Wall]) -> (Vec<Pt>, Vec<Edge>) {
    let mut nodes: Vec<Pt> = Vec::new();
    let mut edges: Vec<Edge> = Vec::new();
    for (i, w) in walls.iter().enumerate() {
        let len = w.len();
        if len <= EPS {
            continue;
        }
        let mut cuts = vec![0.0, len];
        for (j, v) in walls.iter().enumerate() {
            if i == j || v.is_empty() {
                continue;
            }
            for end in [v.a, v.b] {
                let t = geom::project_on_segment(end, w.a, w.b);
                if w.at(t).near(end) {
                    cuts.push(t);
                }
            }
            if let Some(x) = geom::line_intersection(w.a, w.dir(), v.a, v.dir()) {
                let (t, s) = ((x - w.a).dot(w.dir()), (x - v.a).dot(v.dir()));
                if t > 0.0 && t < len && s > -EPS && s < v.len() + EPS {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let mut kept: Vec<f64> = Vec::new();
        for t in cuts {
            if kept.last().is_none_or(|k| t - k > EPS) {
                kept.push(t);
            }
        }
        // The far end itself may have been swallowed by a cut next to it.
        *kept.last_mut().expect("starts with 0") = len;
        for pair in kept.windows(2) {
            let ends = [pair[0], pair[1]].map(|t| {
                let p = w.at(t);
                nodes.iter().position(|n| n.dist(p) <= 2.0 * EPS).unwrap_or_else(|| {
                    nodes.push(p);
                    nodes.len() - 1
                })
            });
            let duplicate = edges
                .iter()
                .any(|e| e.nodes == ends || (e.nodes[0] == ends[1] && e.nodes[1] == ends[0]));
            if ends[0] != ends[1] && !duplicate {
                edges.push(Edge { wall: i, from: pair[0], to: pair[1], nodes: ends });
            }
        }
    }
    (nodes, edges)
}

/// Joins the left side of wall `h` with the right side of `g`, the next wall
/// around the node. Each is (direction, half thickness, length).
fn corner(node: Pt, h: (Pt, f64, f64), g: (Pt, f64, f64)) -> (Pt, Pt) {
    let left = node + h.0.perp() * h.1;
    let right = node - g.0.perp() * g.1;
    let Some(x) = geom::line_intersection(left, h.0, right, g.0) else {
        return (left, right);
    };
    let inner = (x - node).dot(h.0) > 0.0;
    // Inside an acute corner the sides meet far from the node, which is right as
    // long as the walls reach that far. Outside it is a spike, cut it off.
    // Square corners always meet, also on the short step between offset walls.
    let limit =
        if inner { h.2.min(g.2).hypot(h.1).max(h.1.hypot(g.1) + EPS) } else { 3.0 * h.1.max(g.1) };
    if x.dist(node) <= limit { (x, x) } else { (left, right) }
}

/// Drops points in the middle of straight runs, and where the line doubles back
/// on itself, as it does where a wall covers a step between two others.
fn simplify(ring: Vec<Pt>) -> Vec<Pt> {
    let n = ring.len();
    let keep: Vec<Pt> = (0..n)
        .filter(|&i| {
            let (p, q, r) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let (d, e) = ((q - p).unit(), (r - q).unit());
            d.cross(e).abs() > 1e-5
        })
        .map(|i| ring[i])
        .collect();
    if keep.len() >= 3 { keep } else { ring }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pt;

    fn walls(list: &[(f64, f64, f64, f64)]) -> Vec<Wall> {
        list.iter()
            .enumerate()
            .map(|(i, &(ax, ay, bx, by))| Wall {
                id: i as Id + 1,
                a: pt(ax, ay),
                b: pt(bx, by),
                thickness: 100.0,
                height: None,
            })
            .collect()
    }

    const BOX: [(f64, f64, f64, f64); 4] = [
        (0., 0., 4000., 0.),
        (4000., 0., 4000., 3000.),
        (4000., 3000., 0., 3000.),
        (0., 3000., 0., 0.),
    ];

    fn areas(l: &Layout) -> Vec<f64> {
        let mut a: Vec<f64> = l.rooms.iter().map(|r| (r.area / 1e4).round() / 100.0).collect();
        a.sort_by(f64::total_cmp);
        a
    }

    #[test]
    fn a_box_is_one_room_measured_inside() {
        let l = Layout::of_walls(&walls(&BOX));
        assert_eq!(areas(&l), [11.31]); // 3.9 × 2.9
        assert!(l.rooms[0].is_rectangle());
        assert_eq!(l.rooms[0].center, pt(2000., 1500.));
        assert_eq!(l.pieces.len(), 4);
        for p in &l.pieces {
            assert_eq!([p.left.room, p.right.room].iter().flatten().count(), 1);
        }
    }

    #[test]
    fn outline_direction_does_not_matter() {
        let mut list = BOX;
        list[1] = (4000., 3000., 4000., 0.);
        list[3] = (0., 0., 0., 3000.);
        assert_eq!(areas(&Layout::of_walls(&walls(&list))), [11.31]);
    }

    #[test]
    fn a_wall_between_walls_makes_two_rooms() {
        let mut list = BOX.to_vec();
        list.push((1500., 0., 1500., 3000.));
        let l = Layout::of_walls(&walls(&list));
        assert_eq!(areas(&l), [4.06, 6.96]);
        assert_eq!(l.pieces.len(), 7);
    }

    #[test]
    fn crossing_walls_make_four_rooms() {
        let mut list = BOX.to_vec();
        list.push((2000., -500., 2000., 3500.));
        list.push((-500., 1500., 4500., 1500.));
        assert_eq!(Layout::of_walls(&walls(&list)).rooms.len(), 4);
    }

    #[test]
    fn a_stub_wall_takes_floor_but_keeps_the_room_whole() {
        let mut list = BOX.to_vec();
        list.push((2000., 0., 2000., 1000.));
        // The stub reaches 950 into the room, 100 thick.
        assert_eq!(areas(&Layout::of_walls(&walls(&list))), [11.22]);
    }

    #[test]
    fn a_box_inside_a_room_is_a_hole() {
        let mut list = BOX.to_vec();
        list.extend([
            (1000., 1000., 2000., 1000.),
            (2000., 1000., 2000., 2000.),
            (2000., 2000., 1000., 2000.),
            (1000., 2000., 1000., 1000.),
        ]);
        let l = Layout::of_walls(&walls(&list));
        assert_eq!(areas(&l), [0.81, 10.1]); // 11.31 - 1.1²
        let outer = l.rooms.iter().find(|r| !r.holes.is_empty()).unwrap();
        assert!(outer.contains(outer.center));
    }

    #[test]
    fn open_or_degenerate_walls_make_no_room() {
        assert!(Layout::of_walls(&walls(&BOX[..3])).rooms.is_empty());
        assert!(Layout::of_walls(&walls(&[(0., 0., 0., 0.)])).pieces.is_empty());
        assert!(Layout::of_walls(&[]).rooms.is_empty());
    }

    #[test]
    fn slanted_rooms_work() {
        let l = Layout::of_walls(&walls(&[
            (0., 0., 4000., 0.),
            (4000., 0., 0., 3000.),
            (0., 3000., 0., 0.),
        ]));
        // Right triangle: inradius 1000 shrinks by 50, so area scales by 0.95².
        assert_eq!(areas(&l), [5.42]);
    }

    #[test]
    fn walls_a_little_out_of_line_join_squarely() {
        let mut list = BOX.to_vec();
        // The upper half of the dividing wall is thicker; its left side is flush.
        list.extend([
            (1500., 0., 1500., 1500.),
            (1480., 1500., 1480., 3000.),
            (1480., 1500., 1500., 1500.),
            (1500., 1500., 4000., 1500.),
        ]);
        let mut walls = walls(&list);
        walls[4].thickness = 120.0;
        walls[5].thickness = 80.0;
        let l = Layout::of_walls(&walls);
        assert_eq!(l.rooms.len(), 3);
        assert!(l.rooms.iter().all(RoomShape::is_rectangle));
        assert!(l.rooms.iter().all(|r| r.outline.len() == 4));
        assert_eq!(areas(&l), [3.35, 3.4, 4.03]);
    }

    #[test]
    fn overlapping_walls_do_not_break_detection() {
        let mut list = BOX.to_vec();
        list.push((1000., 0., 3000., 0.));
        assert_eq!(areas(&Layout::of_walls(&walls(&list))), [11.31]);
    }
}
