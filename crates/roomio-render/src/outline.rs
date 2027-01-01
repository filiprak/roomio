//! Finds the edges of a mesh worth drawing as lines: where it ends, where it
//! folds, and where a round shape may turn away from the eye.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use roomio_core::solid::Mesh;
use std::collections::{HashMap, HashSet};

/// Faces that meet at less than this angle (30°, as a cosine) count as round.
const FOLD: f32 = 0.866;
/// Faces flatter than this have no edge between them (about 0.8°).
const FLAT: f32 = 0.9999;
/// Open edges are compared with each other, which takes too long for more.
const MAX_OPEN: usize = 2000;

/// One corner of the thin rectangle that a line is drawn as. All four corners
/// of a line are the same; the shader tells them apart by their index.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct LineVertex {
    a: [f32; 3],
    b: [f32; 3],
    /// The direction one face looks in; w is 1 if this is a fold or border,
    /// and 0 if it only shows as the silhouette of something round.
    n1: [i16; 4],
    /// The same for the other face.
    n2: [i16; 4],
}

/// A face, as seen from one of its edges.
#[derive(Clone, Copy)]
struct Face {
    normal: Vec3,
    /// From the edge across the face.
    into: Vec3,
}

type Edges = HashMap<(u32, u32), Vec<Face>>;

fn add(edges: &mut Edges, a: u32, b: u32, face: Face) {
    if a != b {
        edges.entry((a.min(b), a.max(b))).or_default().push(face);
    }
}

/// Whether an edge lies in the middle of a flat surface. Faces may touch the
/// surface from behind there, like the hidden end of a wall inside another.
fn is_flat(faces: &[Face]) -> bool {
    faces.iter().enumerate().any(|(i, a)| {
        let continues = |b: &Face| a.normal.dot(b.normal) > FLAT && a.into.dot(b.into) < 0.0;
        faces[i + 1..].iter().any(continues) && faces.iter().all(|c| a.normal.dot(c.into) < 0.02)
    })
}

/// Four vertices for each line.
pub(crate) fn lines(mesh: &Mesh) -> Vec<LineVertex> {
    let (points, index) = weld(mesh);
    let mut edges = Edges::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| index[i as usize]);
        let [p, q, r] = [a, b, c].map(|i| points[i as usize]);
        let Some(normal) = (q - p).cross(r - p).try_normalize() else { continue };
        for (a, b, way) in [(a, b, q - p), (b, c, r - q), (c, a, p - r)] {
            // Counter-clockwise, so the face is to the left of its edges.
            add(&mut edges, a, b, Face { normal, into: normal.cross(way).normalize_or_zero() });
        }
    }
    join_open(&mut edges, &points);

    let mut lines = Vec::new();
    for ((a, b), faces) in edges {
        if is_flat(&faces) {
            continue;
        }
        let (first, second, hard) = match faces[..] {
            [a] => (a.normal, a.normal, true),
            [a, b] => (a.normal, b.normal, a.normal.dot(b.normal) < FOLD),
            // One of these always faces the eye.
            _ => (faces[0].normal, -faces[0].normal, true),
        };
        let pack = |n: Vec3| {
            n.extend(hard as u32 as f32).to_array().map(|v| (v * i16::MAX as f32).round() as i16)
        };
        let [a, b] = [a, b].map(|i| points[i as usize].to_array());
        lines.extend([LineVertex { a, b, n1: pack(first), n2: pack(second) }; 4]);
    }
    lines
}

/// Meshes repeat a point for every normal it has; this finds the points that
/// are in the same place. Returns them, and which one each vertex is.
fn weld(mesh: &Mesh) -> (Vec<Vec3>, Vec<u32>) {
    let all = || mesh.positions.iter().map(|p| Vec3::from(*p));
    let min = all().fold(Vec3::MAX, Vec3::min);
    let size = (all().fold(Vec3::MIN, Vec3::max) - min).max_element().max(1e-6);
    let mut points = Vec::new();
    let mut known = HashMap::new();
    let index = all()
        .map(|p| {
            let key = ((p - min) / size * 1e5).round().as_ivec3();
            *known.entry(key).or_insert_with(|| {
                points.push(p);
                points.len() as u32 - 1
            })
        })
        .collect();
    (points, index)
}

/// A wall with a window is made of rectangles of different heights, whose
/// sides touch without having the same ends. Cuts such sides at each other's
/// ends, so that the parts pair up and vanish in the flat surface.
fn join_open(edges: &mut Edges, points: &[Vec3]) {
    let open: Vec<_> =
        edges.iter().filter(|(_, f)| f.len() == 1).map(|(k, f)| (*k, f[0])).collect();
    if open.len() > MAX_OPEN {
        return;
    }
    let ends: HashSet<u32> = open.iter().flat_map(|((a, b), _)| [*a, *b]).collect();
    let mut cuts = Vec::new();
    for &((a, b), face) in &open {
        let (p, q) = (points[a as usize], points[b as usize]);
        let (way, length) = (q - p).normalize_and_length();
        let near = length * 1e-4;
        let mut on: Vec<(f32, u32)> = ends
            .iter()
            .filter_map(|&i| {
                let to = points[i as usize] - p;
                let along = to.dot(way);
                let inside = along > near && along < length - near;
                (inside && (to - way * along).length() < near).then_some((along, i))
            })
            .collect();
        if !on.is_empty() {
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            cuts.push(((a, b), face, on));
        }
    }
    for (key, ..) in &cuts {
        edges.remove(key);
    }
    for ((a, b), face, on) in cuts {
        let stops: Vec<u32> =
            [a].into_iter().chain(on.into_iter().map(|x| x.1)).chain([b]).collect();
        stops.windows(2).for_each(|w| add(edges, w[0], w[1], face));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(mesh: &Mesh) -> usize {
        lines(mesh).len() / 4
    }

    fn sheet(quads: &[[[f32; 2]; 4]]) -> Mesh {
        let mut mesh = Mesh::default();
        for quad in quads {
            let i = mesh.positions.len() as u32;
            mesh.positions.extend(quad.map(|[x, y]| [x, y, 0.0]));
            mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|k| i + k));
        }
        mesh
    }

    #[test]
    fn a_box_has_twelve_edges_and_no_diagonals() {
        let lines = lines(&Mesh::block([600.0, 700.0, 800.0]));
        assert_eq!(lines.len() / 4, 12);
        assert!(lines.iter().all(|l| l.n1[3] == i16::MAX), "all of them always show");
    }

    #[test]
    fn flat_pieces_of_different_heights_have_no_line_between_them() {
        // One tall piece, next to it a low and a high one that touch.
        let mesh = sheet(&[
            [[0., 0.], [1., 0.], [1., 3.], [0., 3.]],
            [[1., 0.], [2., 0.], [2., 1.], [1., 1.]],
            [[1., 1.], [2., 1.], [2., 3.], [1., 3.]],
        ]);
        // What is left is the border: 2 pieces below, 2 above, 2 right, 1 left.
        assert_eq!(count(&mesh), 7);
    }

    #[test]
    fn what_hides_behind_a_surface_has_no_line_on_it() {
        let front =
            [[[0., 0.], [1., 0.], [1., 1.], [0., 1.]], [[1., 0.], [2., 0.], [2., 1.], [1., 1.]]];
        for (depth, borders) in [(-1.0, 6 + 3), (1.0, 6 + 4)] {
            let mut mesh = sheet(&front);
            let i = mesh.positions.len() as u32;
            mesh.positions.extend([[1., 0., 0.], [1., 1., 0.], [1., 1., depth], [1., 0., depth]]);
            mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|k| i + k));
            assert_eq!(count(&mesh), borders, "a face going to {depth}");
        }
    }

    #[test]
    fn round_shapes_only_have_a_silhouette() {
        let mut mesh = Mesh::default();
        const N: u32 = 24;
        for i in 0..N {
            let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
            mesh.positions.extend([[c, 0.0, s], [c, 1.0, s]]);
            let (a, b) = (i * 2, (i + 1) % N * 2);
            mesh.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
        }
        let lines = lines(&mesh);
        let soft = lines.iter().filter(|l| l.n1[3] == 0).count() / 4;
        assert_eq!((soft, lines.len() / 4), (24, 72), "24 sides, and two open rims");
    }

    #[test]
    fn nothing_has_no_lines() {
        assert_eq!(count(&Mesh::default()), 0);
    }
}
