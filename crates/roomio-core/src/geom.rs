//! Small 2D geometry kit. Coordinates are millimetres, x right, y down.

use i_overlay::core::{fill_rule::FillRule, overlay_rule::OverlayRule};
use i_overlay::float::single::SingleFloatOverlay;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

/// Points closer than this are the same point.
pub const EPS: f64 = 1.0;

/// A point or vector. Serialises as `[x, y]`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(from = "[f64; 2]", into = "[f64; 2]")]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

pub const fn pt(x: f64, y: f64) -> Pt {
    Pt { x, y }
}

impl From<[f64; 2]> for Pt {
    fn from([x, y]: [f64; 2]) -> Self {
        pt(x, y)
    }
}
impl From<Pt> for [f64; 2] {
    fn from(p: Pt) -> Self {
        [p.x, p.y]
    }
}
impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        pt(self.x * k, self.y * k)
    }
}
impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        pt(-self.x, -self.y)
    }
}

impl Pt {
    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: Pt) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: Pt) -> f64 {
        (self - o).len()
    }
    pub fn near(self, o: Pt) -> bool {
        self.dist(o) <= EPS
    }
    /// Unit vector, or zero for a zero vector.
    pub fn unit(self) -> Pt {
        let l = self.len();
        if l > 1e-9 { self * (1.0 / l) } else { pt(0.0, 0.0) }
    }
    /// The vector turned a quarter turn (x axis onto y axis).
    pub fn perp(self) -> Pt {
        pt(-self.y, self.x)
    }
    pub fn rotated(self, degrees: f64) -> Pt {
        let (s, c) = degrees.to_radians().sin_cos();
        pt(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn lerp(self, o: Pt, t: f64) -> Pt {
        self + (o - self) * t
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    /// Rounded to 0.01 mm, which keeps files tidy and comparisons stable.
    pub fn tidy(self) -> Pt {
        pt(tidy(self.x), tidy(self.y))
    }
}

pub fn tidy(v: f64) -> f64 {
    // Adding zero turns -0 into 0.
    (v * 100.0).round() / 100.0 + 0.0
}

/// Distance along `a`→`b` of the point on the segment closest to `p`.
pub fn project_on_segment(p: Pt, a: Pt, b: Pt) -> f64 {
    let d = b - a;
    let len = d.len();
    if len < 1e-9 { 0.0 } else { ((p - a).dot(d) / len).clamp(0.0, len) }
}

pub fn closest_on_segment(p: Pt, a: Pt, b: Pt) -> Pt {
    a + (b - a).unit() * project_on_segment(p, a, b)
}

/// Intersection of two infinite lines given as point and direction.
pub fn line_intersection(p: Pt, d: Pt, q: Pt, e: Pt) -> Option<Pt> {
    let den = d.cross(e);
    if den.abs() < 1e-6 * d.len() * e.len() {
        return None;
    }
    Some(p + d * ((q - p).cross(e) / den))
}

/// Shoelace area; positive when the ring turns from the x axis towards y.
pub fn signed_area(ring: &[Pt]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].cross(ring[(i + 1) % n])).sum::<f64>() / 2.0
}

pub fn contains(ring: &[Pt], p: Pt) -> bool {
    let mut inside = false;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

/// Bounding box as (min, max). Empty input gives `None`.
pub fn bounds(points: impl IntoIterator<Item = Pt>) -> Option<(Pt, Pt)> {
    points.into_iter().fold(None, |acc, p| {
        let (lo, hi) = acc.unwrap_or((p, p));
        Some((pt(lo.x.min(p.x), lo.y.min(p.y)), pt(hi.x.max(p.x), hi.y.max(p.y))))
    })
}

fn edge_distance(rings: &[&[Pt]], p: Pt) -> f64 {
    rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
        .map(|(a, b)| p.dist(closest_on_segment(p, a, b)))
        .fold(f64::INFINITY, f64::min)
}

/// A point comfortably inside a ring with holes: where a label belongs.
pub fn interior_point(ring: &[Pt], holes: &[Vec<Pt>]) -> Pt {
    let Some((lo, hi)) = bounds(ring.iter().copied()) else { return Pt::default() };
    let rings: Vec<&[Pt]> = std::iter::once(ring).chain(holes.iter().map(Vec::as_slice)).collect();
    let score = |p: Pt| {
        let inside = contains(ring, p) && !holes.iter().any(|h| contains(h, p));
        if inside { edge_distance(&rings, p) } else { -edge_distance(&rings, p) }
    };
    // Coarse grid, then refine around the best cell. The centre is tried first
    // so that plain rectangles get exactly their centre.
    let mut best = lo.lerp(hi, 0.5);
    let mut best_score = score(best);
    let mut step = pt(hi.x - lo.x, hi.y - lo.y) * (1.0 / 16.0);
    for round in 0..5 {
        let (centre, reach) = if round == 0 { (lo.lerp(hi, 0.5), 8) } else { (best, 2) };
        for i in -reach..=reach {
            for j in -reach..=reach {
                let p = centre + pt(step.x * i as f64, step.y * j as f64);
                let s = score(p);
                if s > best_score + 0.5 {
                    (best, best_score) = (p, s);
                }
            }
        }
        step = step * 0.4;
    }
    best
}

/// An outline with its holes.
type Shape = (Vec<Pt>, Vec<Vec<Pt>>);

/// The part of `shapes` inside `ring`.
pub fn intersection(shapes: &[Shape], ring: &[Pt]) -> Vec<Shape> {
    overlay(shapes, ring, OverlayRule::Intersect)
}

/// The part of `shapes` outside `ring`.
pub fn difference(shapes: &[Shape], ring: &[Pt]) -> Vec<Shape> {
    overlay(shapes, ring, OverlayRule::Difference)
}

fn overlay(shapes: &[Shape], ring: &[Pt], rule: OverlayRule) -> Vec<Shape> {
    let plain = |r: &[Pt]| r.iter().map(|p| [p.x, p.y]).collect::<Vec<[f64; 2]>>();
    let subject: Vec<Vec<[f64; 2]>> = shapes
        .iter()
        .flat_map(|(outline, holes)| std::iter::once(outline).chain(holes))
        .map(|r| plain(r))
        .collect();
    let clip = vec![plain(ring)];
    let back = |r: Vec<[f64; 2]>| r.into_iter().map(|p| Pt::from(p).tidy()).collect::<Vec<Pt>>();
    subject
        .overlay(&clip, rule, FillRule::EvenOdd)
        .into_iter()
        .filter_map(|contours| {
            let mut rings = contours.into_iter().map(back);
            Some((rings.next()?, rings.collect()))
        })
        // Slivers along walls that are a hair out of line.
        .filter(|(outline, _): &Shape| signed_area(outline).abs() > 1.0)
        .collect()
}

/// Triangulates a ring with holes; returns triangles of points.
pub fn triangulate(ring: &[Pt], holes: &[Vec<Pt>]) -> Vec<[Pt; 3]> {
    let mut points: Vec<Pt> = ring.to_vec();
    let mut starts = Vec::new();
    for h in holes {
        starts.push(points.len());
        points.extend(h);
    }
    let flat: Vec<f64> = points.iter().flat_map(|p| [p.x, p.y]).collect();
    let indices = earcutr::earcut(&flat, &starts, 2).unwrap_or_default();
    indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| points[i])).collect()
}
