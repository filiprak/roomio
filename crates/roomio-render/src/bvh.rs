//! Sorts triangles into a tree of boxes, so that a ray only has to look at a
//! few of them. Built here, walked on the GPU by `trace.wgsl`.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

const BINS: usize = 16;
/// Most triangles in a leaf. On the GPU another pair of boxes is cheaper to
/// test than a triangle.
const LEAF: usize = 1;
/// Below this depth triangles are halved, whatever it costs, so that the tree
/// fits the stack of the shader (48) with up to 2^24 triangles.
const DEEP: u32 = 22;

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    const NONE: Self = Self { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY };
    /// A place that no ray reaches.
    const NOWHERE: Self = Self { min: Vec3::splat(1e30), max: Vec3::splat(1e30) };

    fn of(points: &[Vec3; 3]) -> Self {
        points.iter().fold(Self::NONE, |b, p| b.with(*p))
    }
    fn with(self, p: Vec3) -> Self {
        Self { min: self.min.min(p), max: self.max.max(p) }
    }
    fn join(self, o: Self) -> Self {
        Self { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    fn area(&self) -> f32 {
        let d = (self.max - self.min).max(Vec3::ZERO);
        d.x * d.y + d.y * d.z + d.z * d.x
    }
}

/// Two boxes and what is in them: `count` triangles from `index` on, or if it
/// is 0 the node `index`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct Node {
    min: [f32; 3],
    index: u32,
    max: [f32; 3],
    count: u32,
    min2: [f32; 3],
    index2: u32,
    max2: [f32; 3],
    count2: u32,
}

struct Child {
    bounds: Bounds,
    index: u32,
    count: u32,
}

impl Node {
    fn new(a: &Child, b: &Child) -> Self {
        Self {
            min: a.bounds.min.into(),
            index: a.index,
            max: a.bounds.max.into(),
            count: a.count,
            min2: b.bounds.min.into(),
            index2: b.index,
            max2: b.bounds.max.into(),
            count2: b.count,
        }
    }
}

struct Entry {
    bounds: Bounds,
    center: Vec3,
    triangle: u32,
}

/// Returns the tree, root first, and the order its leaves expect triangles in.
pub fn build(triangles: &[[Vec3; 3]]) -> (Vec<Node>, Vec<u32>) {
    let mut entries: Vec<Entry> = (0..)
        .zip(triangles)
        .map(|(triangle, points)| {
            let bounds = Bounds::of(points);
            Entry { bounds, center: (bounds.min + bounds.max) / 2.0, triangle }
        })
        .collect();
    let mut nodes = vec![Node::zeroed()];
    let nothing = || Child { bounds: Bounds::NOWHERE, index: 0, count: 0 };
    if entries.len() <= LEAF {
        let all = if entries.is_empty() { nothing() } else { leaf(&entries, 0) };
        nodes[0] = Node::new(&all, &nothing());
    } else {
        split(&mut entries, 0, 0, 0, &mut nodes);
    }
    (nodes, entries.iter().map(|e| e.triangle).collect())
}

fn leaf(entries: &[Entry], first: usize) -> Child {
    let bounds = entries.iter().fold(Bounds::NONE, |b, e| b.join(e.bounds));
    Child { bounds, index: first as u32, count: entries.len() as u32 }
}

/// Divides `entries`, which start at `first` of all, between the two sides of
/// the node `at`.
fn split(entries: &mut [Entry], first: usize, at: usize, depth: u32, nodes: &mut Vec<Node>) {
    let middle = if depth < DEEP { cheapest(entries) } else { None };
    let middle = middle.unwrap_or_else(|| halve(entries));
    let (left, right) = entries.split_at_mut(middle);
    let mut side = |part: &mut [Entry], first: usize| {
        let mut child = leaf(part, first);
        if part.len() > LEAF {
            nodes.push(Node::zeroed());
            (child.index, child.count) = (nodes.len() as u32 - 1, 0);
            split(part, first, child.index as usize, depth + 1, nodes);
        }
        child
    };
    let (a, b) = (side(left, first), side(right, first + middle));
    nodes[at] = Node::new(&a, &b);
}

/// Sorts entries into two groups that rays are least likely to hit both of.
fn cheapest(entries: &mut [Entry]) -> Option<usize> {
    let centers = entries.iter().fold(Bounds::NONE, |b, e| b.with(e.center));
    let size = centers.max - centers.min;
    let bin = |e: &Entry, axis: usize| {
        let t = (e.center[axis] - centers.min[axis]) / size[axis];
        ((t * BINS as f32) as usize).min(BINS - 1)
    };
    let mut best: Option<(f32, usize, usize)> = None;
    for axis in (0..3).filter(|a| size[*a] > 1e-6) {
        let mut bins = [(Bounds::NONE, 0usize); BINS];
        for e in entries.iter() {
            let b = &mut bins[bin(e, axis)];
            *b = (b.0.join(e.bounds), b.1 + 1);
        }
        let mut right = [0.0; BINS];
        let (mut bounds, mut count) = (Bounds::NONE, 0);
        for i in (1..BINS).rev() {
            (bounds, count) = (bounds.join(bins[i].0), count + bins[i].1);
            right[i] = bounds.area() * count as f32;
        }
        (bounds, count) = (Bounds::NONE, 0);
        for i in 1..BINS {
            (bounds, count) = (bounds.join(bins[i - 1].0), count + bins[i - 1].1);
            let cost = bounds.area() * count as f32 + right[i];
            let real = count > 0 && count < entries.len();
            if real && best.is_none_or(|(c, ..)| cost < c) {
                best = Some((cost, axis, i));
            }
        }
    }
    let (_, axis, limit) = best?;
    let mut middle = 0;
    for i in 0..entries.len() {
        if bin(&entries[i], axis) < limit {
            entries.swap(i, middle);
            middle += 1;
        }
    }
    Some(middle)
}

fn halve(entries: &mut [Entry]) -> usize {
    let b = entries.iter().fold(Bounds::NONE, |b, e| b.with(e.center));
    let axis = (b.max - b.min).max_position();
    let middle = entries.len() / 2;
    entries.select_nth_unstable_by(middle, |a, b| a.center[axis].total_cmp(&b.center[axis]));
    middle
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that boxes hold their triangles and returns the depth.
    fn check(nodes: &[Node], at: usize, sorted: &[[Vec3; 3]], seen: &mut [bool]) -> u32 {
        let n = nodes[at];
        let sides = [(n.min, n.max, n.index, n.count), (n.min2, n.max2, n.index2, n.count2)];
        let mut deepest = 0;
        for (min, max, index, count) in sides {
            if min[0] >= 1e30 {
                continue;
            }
            if count == 0 {
                deepest = deepest.max(check(nodes, index as usize, sorted, seen));
            }
            for i in index as usize..(index + count) as usize {
                assert!(!std::mem::replace(&mut seen[i], true), "in one leaf only");
                for p in sorted[i] {
                    assert!(p.cmpge(min.into()).all() && p.cmple(max.into()).all());
                }
            }
        }
        deepest + 1
    }

    fn depth(triangles: &[[Vec3; 3]]) -> u32 {
        let (nodes, order) = build(triangles);
        let sorted: Vec<_> = order.iter().map(|i| triangles[*i as usize]).collect();
        let mut seen = vec![false; triangles.len()];
        let depth = check(&nodes, 0, &sorted, &mut seen);
        assert!(seen.iter().all(|s| *s), "nothing is lost");
        depth
    }

    #[test]
    fn every_triangle_is_in_the_tree_once() {
        let at = |i: usize| {
            let p = Vec3::new((i * 37 % 101) as f32, (i * 53 % 89) as f32, (i * 71 % 97) as f32);
            [p, p + Vec3::X, p + Vec3::Y]
        };
        for n in [0, 1, 4, 5, 3000] {
            depth(&(0..n).map(at).collect::<Vec<_>>());
        }
    }

    #[test]
    fn awkward_triangles_do_not_make_it_too_deep() {
        let same = vec![[Vec3::ZERO, Vec3::X, Vec3::Y]; 5000];
        assert!(depth(&same) < 48);
        // Ever smaller ones, where each cut only splits off a few.
        let shrinking: Vec<_> = (0..5000)
            .map(|i| {
                let p = Vec3::splat(0.98f32.powi(i));
                [p, p * 1.001, p + Vec3::X * p.x * 0.001]
            })
            .collect();
        assert!(depth(&shrinking) < 48);
    }
}
