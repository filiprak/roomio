//! Lays all surfaces of a scene flat next to each other in one picture, the
//! atlas, so that each spot of them has a pixel to keep its light in.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use roomio_core::solid::Mesh;
use std::collections::HashMap;

/// Pixels per metre, if there is room for that many.
const DENSITY: f32 = 40.0;
/// Most pixels in an atlas. More would take too long to light.
const MAX_AREA: f32 = 1.2e6;
/// Empty pixels around each chart, so that none gets light from another.
const BORDER: u32 = 1;
/// How far pixels may stick out from their triangle, in pixels.
const REACH: f32 = 1.5;
/// Spots keep this far from edges in metres, where they could slip into the
/// next wall.
const INSET: f32 = 0.002;
pub const NONE: u32 = u32::MAX;

/// A mesh to lay flat.
pub struct Piece<'a> {
    pub mesh: &'a Mesh,
    pub transform: Mat4,
    /// Made of large flat faces, which stay whole even if cut by windows.
    pub flat: bool,
    /// Number of each triangle in the tree of boxes, or `NONE`.
    pub triangles: &'a [u32],
}

/// The point of a triangle that a pixel of the atlas is for.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Spot {
    pub triangle: u32,
    pub bary: [f32; 2],
}

/// A mesh whose corners know their place in the atlas, from 0 to 1.
pub struct Flat {
    /// Position, normal, texture and atlas coordinates.
    pub vertices: Vec<[f32; 10]>,
    pub indices: Vec<u32>,
}

pub struct Atlas {
    pub width: u32,
    pub height: u32,
    /// Size of a pixel in metres.
    pub texel: f32,
    pub meshes: Vec<Flat>,
    pub spots: Vec<Spot>,
    /// Where triangles of the tree have their corners in the atlas, from 0 to 1.
    pub corners: Vec<(u32, [Vec2; 3])>,
}

/// Neighbouring triangles that face about the same way.
struct Chart {
    piece: usize,
    triangles: Vec<u32>,
    /// Axes of the plane they are laid onto.
    u: Vec3,
    v: Vec3,
    min: Vec2,
    size: Vec2,
}

impl Chart {
    /// Width and height in pixels, with the border.
    fn pixels(&self, density: f32) -> [u32; 2] {
        (self.size * density).to_array().map(|v| v.ceil() as u32 + 1 + 2 * BORDER)
    }
}

/// Positions in metres, but not turned, so that boxes fit well.
fn straight(piece: &Piece) -> Vec<Vec3> {
    let m = piece.transform;
    let scale = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    piece.mesh.positions.iter().map(|p| Vec3::from(*p) * scale).collect()
}

fn corners(mesh: &Mesh, t: u32) -> [usize; 3] {
    let t = t as usize * 3;
    [mesh.indices[t] as usize, mesh.indices[t + 1] as usize, mesh.indices[t + 2] as usize]
}

pub fn unwrap(pieces: &[Piece]) -> Atlas {
    let points: Vec<_> = pieces.iter().map(straight).collect();
    let mut charts = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        cut(i, piece, &points[i], &mut charts);
    }
    let mut density = DENSITY;
    let (width, height, places) = loop {
        let (width, height, places) = pack(&charts, density);
        // Tiny charts do not shrink; something has to give in the end.
        if (width * height) as f32 <= MAX_AREA || density < 1.0 {
            break (width, height, places);
        }
        density *= 0.8;
    };
    let size = Vec2::new(width as f32, height as f32);
    let mut meshes: Vec<Flat> =
        pieces.iter().map(|_| Flat { vertices: Vec::new(), indices: Vec::new() }).collect();
    let empty = Spot { triangle: NONE, bary: [0.0; 2] };
    let mut spots = vec![empty; (width * height) as usize];
    let mut corners_of = Vec::new();
    let mut distances = vec![f32::INFINITY; spots.len()];
    for (chart, place) in charts.iter().zip(places) {
        let (piece, points) = (&pieces[chart.piece], &points[chart.piece]);
        let mesh = piece.mesh;
        let flat = &mut meshes[chart.piece];
        let origin = Vec2::new(place[0] as f32, place[1] as f32) + BORDER as f32 + 0.5;
        let at = |i: usize| {
            let p = Vec2::new(points[i].dot(chart.u), points[i].dot(chart.v));
            origin + (p - chart.min) * density
        };
        let mut copies: HashMap<usize, u32> = HashMap::new();
        for &t in &chart.triangles {
            let c = corners(mesh, t);
            for i in c {
                let copy = *copies.entry(i).or_insert_with(|| {
                    let ([a, b, c], [d, e, f], [g, h]) =
                        (mesh.positions[i], mesh.normals[i], mesh.uvs[i]);
                    let [x, y] = (at(i) / size).to_array();
                    flat.vertices.push([a, b, c, d, e, f, g, h, x, y]);
                    flat.vertices.len() as u32 - 1
                });
                flat.indices.push(copy);
            }
            let triangle = piece.triangles[t as usize];
            if triangle != NONE {
                corners_of.push((triangle, c.map(|i| at(i) / size)));
                let [w, h] = chart.pixels(density);
                let end = [place[0] + w, place[1] + h];
                fill(c.map(at), density, width, (place, end), |i, distance, bary| {
                    if distance < distances[i] {
                        distances[i] = distance;
                        spots[i] = Spot { triangle, bary };
                    }
                });
            }
        }
    }
    Atlas { width, height, texel: 1.0 / density, meshes, spots, corners: corners_of }
}

/// Divides a mesh into charts.
fn cut(index: usize, piece: &Piece, points: &[Vec3], charts: &mut Vec<Chart>) {
    let count = piece.mesh.indices.len() as u32 / 3;
    let normal = |t: u32| {
        let [a, b, c] = corners(piece.mesh, t).map(|i| points[i]);
        (b - a).cross(c - a)
    };
    let normals: Vec<Vec3> = (0..count).map(normal).collect();
    let mut add = |triangles: Vec<u32>, n: Vec3| {
        // Upright faces stay upright, so that walls become neat rectangles.
        let u = if n.y.abs() > 0.9 { Vec3::X } else { Vec3::Y.cross(n).normalize() };
        let u = (u - n * n.dot(u)).normalize_or(Vec3::X);
        let v = n.cross(u);
        let (mut min, mut max) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for i in triangles.iter().flat_map(|t| corners(piece.mesh, *t)) {
            let p = Vec2::new(points[i].dot(u), points[i].dot(v));
            (min, max) = (min.min(p), max.max(p));
        }
        charts.push(Chart { piece: index, triangles, u, v, min, size: max - min });
    };
    let round = |v: f32, step: f32| (v / step).round() as i32;
    if piece.flat {
        let mut planes: HashMap<[i32; 4], Vec<u32>> = HashMap::new();
        let mut order = Vec::new();
        for t in 0..count {
            let n = normals[t as usize].normalize_or(Vec3::Y);
            let d = n.dot(points[corners(piece.mesh, t)[0]]);
            let key = [round(n.x, 0.01), round(n.y, 0.01), round(n.z, 0.01), round(d, 0.001)];
            let plane = planes.entry(key).or_default();
            if plane.is_empty() {
                order.push(key);
            }
            plane.push(t);
        }
        for key in order {
            let triangles = planes.remove(&key).expect("listed once");
            let n = normals[triangles[0] as usize].normalize_or(Vec3::Y);
            add(triangles, n);
        }
        return;
    }
    // Triangles are neighbours if two corners are in the same places, even if
    // the file has them twice.
    let mut places: HashMap<[i32; 3], u32> = HashMap::new();
    let same: Vec<u32> = points
        .iter()
        .map(|p| {
            let next = places.len() as u32;
            *places.entry(p.to_array().map(|v| round(v, 1e-4))).or_insert(next)
        })
        .collect();
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    let sides = |t: u32| {
        let [a, b, c] = corners(piece.mesh, t).map(|i| same[i]);
        [(a, b), (b, c), (c, a)].map(|(a, b)| (a.min(b), a.max(b)))
    };
    for t in 0..count {
        sides(t).into_iter().for_each(|e| edges.entry(e).or_default().push(t));
    }
    // Starting from large triangles gives fewer and better charts.
    let mut order: Vec<u32> = (0..count).collect();
    order.sort_by(|a, b| {
        let area = |t: &u32| normals[*t as usize].length_squared();
        area(b).total_cmp(&area(a))
    });
    let mut used = vec![false; count as usize];
    for seed in order {
        if std::mem::replace(&mut used[seed as usize], true) {
            continue;
        }
        let n = normals[seed as usize].normalize_or(Vec3::Y);
        let mut triangles = vec![seed];
        let mut next = 0;
        while next < triangles.len() {
            for e in sides(triangles[next]) {
                for &t in &edges[&e] {
                    let same_way = normals[t as usize].normalize_or(n).dot(n) > 0.7;
                    if same_way && !used[t as usize] {
                        used[t as usize] = true;
                        triangles.push(t);
                    }
                }
            }
            next += 1;
        }
        add(triangles, n);
    }
}

/// Finds a place for each chart in rows from top to bottom. Returns the size of
/// the atlas too.
fn pack(charts: &[Chart], density: f32) -> (u32, u32, Vec<[u32; 2]>) {
    let sizes: Vec<_> = charts.iter().map(|c| c.pixels(density)).collect();
    let area: f32 = sizes.iter().map(|[w, h]| (w * h) as f32).sum();
    let widest = sizes.iter().map(|s| s[0]).max().unwrap_or(1);
    let width = ((area * 1.1).sqrt() as u32).max(widest).next_multiple_of(8);
    let mut order: Vec<usize> = (0..charts.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(sizes[*i][1]));
    let mut places = vec![[0, 0]; charts.len()];
    let (mut x, mut y, mut row) = (0, 0, 0);
    for i in order {
        let [w, h] = sizes[i];
        if x + w > width {
            (x, y, row) = (0, y + row, 0);
        }
        places[i] = [x, y];
        (x, row) = (x + w, row.max(h));
    }
    (width, (y + row).max(1).next_multiple_of(8), places)
}

/// Calls `set` with the index of each pixel in or near a triangle, how far from
/// it that is, and the nearest point of the triangle.
fn fill(
    [a, b, c]: [Vec2; 3],
    density: f32,
    width: u32,
    (start, end): ([u32; 2], [u32; 2]),
    mut set: impl FnMut(usize, f32, [f32; 2]),
) {
    let (e, f) = (b - a, c - a);
    let area = e.perp_dot(f);
    let low = (a.min(b).min(c) - REACH).max(Vec2::ZERO);
    let high = a.max(b).max(c) + REACH;
    let center = (a + b + c) / 3.0;
    for y in (low.y as u32).max(start[1])..(high.y as u32 + 1).min(end[1]) {
        for x in (low.x as u32).max(start[0])..(high.x as u32 + 1).min(end[0]) {
            let p = Vec2::new(x as f32, y as f32) + 0.5;
            let mut q = nearest([a, b, c], p);
            let distance = q.distance(p);
            if distance > REACH {
                continue;
            }
            if to_edge([a, b, c], q) < INSET * density {
                let inwards = center - q;
                q += inwards * (INSET * density / inwards.length().max(1e-6)).min(1.0);
            }
            // A sliver has no inside; its first corner will do.
            let bary = if area.abs() > 1e-9 {
                [(q - a).perp_dot(f) / area, e.perp_dot(q - a) / area]
            } else {
                [0.0; 2]
            };
            set((y * width + x) as usize, distance, bary);
        }
    }
}

/// The point of a triangle nearest to another; the same one if it is inside.
fn nearest(t: [Vec2; 3], p: Vec2) -> Vec2 {
    let side = |i: usize| (t[(i + 1) % 3] - t[i]).perp_dot(p - t[i]);
    let (a, b, c) = (side(0), side(1), side(2));
    if (a >= 0.0 && b >= 0.0 && c >= 0.0) || (a <= 0.0 && b <= 0.0 && c <= 0.0) {
        return p;
    }
    (0..3)
        .map(|i| {
            let (a, d) = (t[i], t[(i + 1) % 3] - t[i]);
            a + d * ((p - a).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0)
        })
        .min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
        .expect("a triangle has sides")
}

/// How far a point in a triangle is from its nearest side.
fn to_edge(t: [Vec2; 3], p: Vec2) -> f32 {
    let side = |i: usize| {
        let along = (t[(i + 1) % 3] - t[i]).normalize_or_zero();
        along.perp_dot(p - t[i]).abs()
    };
    side(0).min(side(1)).min(side(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Mesh {
        Mesh::block([1000.0, 500.0, 2000.0])
    }

    #[test]
    fn a_box_becomes_six_charts_that_do_not_overlap() {
        let mesh = block();
        let triangles: Vec<u32> = (0..12).collect();
        for flat in [true, false] {
            let piece =
                Piece { mesh: &mesh, transform: Mat4::IDENTITY, flat, triangles: &triangles };
            let mut charts = Vec::new();
            cut(0, &piece, &straight(&piece), &mut charts);
            assert_eq!(charts.len(), 6);

            let atlas = unwrap(&[piece]);
            assert_eq!(atlas.meshes[0].indices.len(), mesh.indices.len());
            // 7 m² of surface in pixels, with a rim that is 1.5 wide.
            let used = atlas.spots.iter().filter(|s| s.triangle != NONE).count() as f32;
            assert_eq!(used, 2.0 * (43.0 * 23.0 + 43.0 * 83.0 + 23.0 * 83.0));
        }
    }

    #[test]
    fn spots_are_where_the_mesh_says() {
        let mesh = block();
        let triangles: Vec<u32> = (0..12).collect();
        let transform = Mat4::from_scale(Vec3::new(2.0, 1.0, 0.5));
        let atlas = unwrap(&[Piece { mesh: &mesh, transform, flat: false, triangles: &triangles }]);
        let flat = &atlas.meshes[0];
        let size = Vec2::new(atlas.width as f32, atlas.height as f32);
        // The triangles are in another order, but each has its own three corners.
        for t in flat.indices.as_chunks::<3>().0 {
            let v = t.map(|i| flat.vertices[i as usize]);
            let uv = v.map(|v| Vec2::new(v[8], v[9]) * size);
            let middle = (uv[0] + uv[1] + uv[2]) / 3.0;
            let spot = atlas.spots[middle.y as usize * atlas.width as usize + middle.x as usize];
            let p = |v: [f32; 10]| transform.transform_point3(Vec3::new(v[0], v[1], v[2]));
            let here = (p(v[0]) + p(v[1]) + p(v[2])) / 3.0;
            let [a, b, c] = corners(&mesh, spot.triangle)
                .map(|i| transform.transform_point3(mesh.positions[i].into()));
            let there = a + (b - a) * spot.bary[0] + (c - a) * spot.bary[1];
            assert!(here.distance(there) < 1.5 * atlas.texel, "{here} {there}");
        }
    }

    #[test]
    fn large_scenes_get_fewer_pixels_per_metre() {
        let mesh = Mesh::block([40_000.0, 3000.0, 40_000.0]);
        let triangles: Vec<u32> = (0..12).collect();
        let atlas = unwrap(&[Piece {
            mesh: &mesh,
            transform: Mat4::IDENTITY,
            flat: true,
            triangles: &triangles,
        }]);
        assert!(atlas.texel > 1.0 / DENSITY);
        assert!((atlas.width * atlas.height) as f32 <= MAX_AREA);
    }
}
