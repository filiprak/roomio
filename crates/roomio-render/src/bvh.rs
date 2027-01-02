//! Sorts triangles into a tree of boxes, so that a ray only has to look at a
//! few of them. Built here, walked on the GPU by `trace.wgsl`.
//!
//! Each node has up to eight children, whose boxes are rounded to a small grid,
//! so that it takes little memory to fetch. They are in an order that suits
//! rays from all sides. First comes a tree of pairs, which is then folded up in
//! the way that is cheapest for rays (Ylitie, Karras and Laine 2017, Efficient
//! Incoherent Ray Traversal on GPUs Through Compressed Wide BVHs).

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

const BINS: usize = 16;
/// Most children of a node.
const WIDE: usize = 8;
/// Most triangles in a leaf; `meta` has a bit for each.
const LEAF: u32 = 3;
/// What it costs to look at a triangle, if a node with its eight boxes is 1.
const TRIANGLE_COST: f32 = 0.3;
/// Below this depth triangles are halved, whatever it costs.
const DEEP: u32 = 22;
/// Most levels of nodes; the same as the stack of the shader.
const STACK: u32 = 24;
/// The smallest step of a grid is 2 to the power of this, in metres, so that
/// rounding in the shader is less than the margin around boxes.
const FINEST: i32 = -16;
/// Margin around boxes in steps of the grid.
const MARGIN: f32 = 0.01;

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    const NONE: Self = Self { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY };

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
    fn center(&self) -> Vec3 {
        (self.min + self.max) / 2.0
    }
}

/// Up to eight boxes and what is in them.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct Node {
    /// Where the grid of the boxes starts.
    origin: [f32; 3],
    /// Its steps, as the exponent bits of a float.
    steps: [u8; 3],
    /// Which children are nodes.
    inner: u8,
    /// The first of the children that are nodes; the others follow it.
    nodes: u32,
    /// The first triangle of the children that are leaves.
    triangles: u32,
    /// 0 if there is no child. For a node 001 and its place + 24. For a leaf a
    /// bit for each triangle, and the number of the first from `triangles` on.
    meta: [u8; WIDE],
    min: [[u8; WIDE]; 3],
    max: [[u8; WIDE]; 3],
}

struct Entry {
    bounds: Bounds,
    center: Vec3,
    triangle: u32,
}

/// Returns the tree, root first, and the order its leaves expect triangles in.
pub fn build(triangles: &[[Vec3; 3]]) -> (Vec<Node>, Vec<u32>) {
    let (wide, depth) = Wide::new(triangles, DEEP);
    // Halving makes it at most 24 deep, with up to 2^24 triangles.
    let wide = if depth <= STACK { wide } else { Wide::new(triangles, 0).0 };
    (wide.nodes, wide.order)
}

/// A part of the tree of pairs: `count` entries from `first` on.
struct Pair {
    bounds: Bounds,
    first: u32,
    count: u32,
    /// The two halves, if there is more than one entry. They come later.
    halves: [u32; 2],
    /// What it costs at least to turn this into one tree, two, and so on.
    costs: [f32; WIDE - 1],
    /// How many of two trees, three, and so on are for the first half. 0 if
    /// fewer trees are better.
    shares: [u8; WIDE - 1],
    leaf: bool,
}

/// Divides `entries`, which start at `first` of all, until they are single.
fn split(entries: &mut [Entry], first: u32, depth: u32, deep: u32, pairs: &mut Vec<Pair>) -> u32 {
    let at = pairs.len();
    pairs.push(Pair {
        bounds: entries.iter().fold(Bounds::NONE, |b, e| b.join(e.bounds)),
        first,
        count: entries.len() as u32,
        halves: [0; 2],
        costs: [0.0; WIDE - 1],
        shares: [0; WIDE - 1],
        leaf: true,
    });
    if entries.len() > 1 {
        let middle = if depth < deep { cheapest(entries) } else { None };
        let middle = middle.unwrap_or_else(|| halve(entries));
        let (left, right) = entries.split_at_mut(middle);
        let a = split(left, first, depth + 1, deep, pairs);
        let b = split(right, first + middle as u32, depth + 1, deep, pairs);
        pairs[at].halves = [a, b];
    }
    at as u32
}

/// Finds the cheapest way to fold up each pair.
fn weigh(pairs: &mut [Pair]) {
    for at in (0..pairs.len()).rev() {
        let p = &pairs[at];
        let area = p.bounds.area();
        let as_leaf = area * p.count as f32 * TRIANGLE_COST;
        if p.count == 1 {
            pairs[at].costs = [as_leaf; WIDE - 1];
            continue;
        }
        let [a, b] = p.halves.map(|i| pairs[i as usize].costs);
        // The least cost of up to `n` trees, and how many are for the first half.
        let share = |n: usize| {
            let all = (1..n).map(|k| (a[k - 1] + b[n - k - 1], k as u8));
            all.min_by(|a, b| a.0.total_cmp(&b.0)).expect("n is at least 2")
        };
        let (children, k) = share(WIDE);
        let as_node = children + area;
        let p = &mut pairs[at];
        p.leaf = p.count <= LEAF && as_leaf <= as_node;
        p.costs[0] = if p.leaf { as_leaf } else { as_node };
        p.shares[WIDE - 2] = k;
        for n in 2..WIDE {
            let (cost, k) = share(n);
            let fewer = p.costs[n - 2];
            (p.costs[n - 1], p.shares[n - 2]) = if cost < fewer { (cost, k) } else { (fewer, 0) };
        }
    }
}

/// Collects the up to `n` trees that are cheapest for a pair.
fn trees(pairs: &[Pair], at: u32, n: usize, found: &mut Vec<u32>) {
    let p = &pairs[at as usize];
    if n == 1 || p.count == 1 {
        found.push(at);
        return;
    }
    match p.shares[n - 2] as usize {
        0 => trees(pairs, at, n - 1, found),
        k => {
            trees(pairs, p.halves[0], k, found);
            trees(pairs, p.halves[1], n - k, found);
        }
    }
}

struct Wide {
    pairs: Vec<Pair>,
    entries: Vec<Entry>,
    nodes: Vec<Node>,
    order: Vec<u32>,
}

impl Wide {
    /// Also returns how many levels it has.
    fn new(triangles: &[[Vec3; 3]], deep: u32) -> (Self, u32) {
        let mut entries: Vec<Entry> = (0..)
            .zip(triangles)
            .map(|(triangle, points)| {
                let bounds = Bounds::of(points);
                Entry { bounds, center: bounds.center(), triangle }
            })
            .collect();
        let mut pairs = Vec::with_capacity(triangles.len() * 2);
        if !entries.is_empty() {
            split(&mut entries, 0, 0, deep, &mut pairs);
            weigh(&mut pairs);
        }
        let order = Vec::with_capacity(entries.len());
        let mut wide = Self { pairs, entries, nodes: vec![Node::zeroed()], order };
        let depth = if triangles.is_empty() { 1 } else { wide.fill(0, 0) };
        (wide, depth)
    }

    /// Makes the node `at` from a pair, and all below it. Returns the levels.
    fn fill(&mut self, at: usize, pair: u32) -> u32 {
        let mut found = Vec::with_capacity(WIDE);
        trees(&self.pairs, pair, WIDE, &mut found);
        let bounds = self.pairs[pair as usize].bounds;
        let children = found.iter().map(|i| self.pairs[*i as usize].bounds.center());
        let places = arrange(children.map(|c| c - bounds.center()));

        let size = bounds.max - bounds.min;
        // The steps have to reach across with a margin on both sides.
        let steps = size.to_array().map(|s| ((s / 254.0).log2().ceil() as i32).max(FINEST));
        let step = Vec3::from(steps.map(|e| 2f32.powi(e)));
        let origin = bounds.min - step * MARGIN;
        let mut node = Node {
            origin: origin.into(),
            steps: steps.map(|e| (e + 127) as u8),
            nodes: self.nodes.len() as u32,
            triangles: self.order.len() as u32,
            ..Node::zeroed()
        };
        let mut below = Vec::with_capacity(WIDE);
        for (place, child) in places.iter().enumerate() {
            let Some(child) = child.map(|c| found[c]) else { continue };
            let p = &self.pairs[child as usize];
            let min = ((p.bounds.min - origin) / step - MARGIN / 2.0).floor();
            let max = ((p.bounds.max - origin) / step + MARGIN / 2.0).ceil();
            for axis in 0..3 {
                node.min[axis][place] = min[axis] as u8;
                node.max[axis][place] = max[axis] as u8;
            }
            if p.leaf {
                let first = self.order.len() as u32 - node.triangles;
                node.meta[place] = (((1 << p.count) - 1) << 5 | first) as u8;
                let entries = &self.entries[p.first as usize..][..p.count as usize];
                self.order.extend(entries.iter().map(|e| e.triangle));
            } else {
                node.inner |= 1 << place;
                node.meta[place] = 1 << 5 | (24 + place) as u8;
                below.push(child);
            }
        }
        self.nodes[at] = node;
        let first = self.nodes.len();
        self.nodes.resize(first + below.len(), Node::zeroed());
        let levels = (first..).zip(below).map(|(at, child)| self.fill(at, child)).max();
        1 + levels.unwrap_or(0)
    }
}

/// Decides which child goes where, given their directions from the middle. A
/// ray visits place `i ^ octant` as number `i`, where the octant has a bit for
/// each axis that the ray goes down. So each place should have what is nearest
/// for the rays that visit it first.
fn arrange(children: impl Iterator<Item = Vec3>) -> [Option<usize>; WIDE] {
    let mut places = [None; WIDE];
    let mut costs = [[0.0; WIDE]; WIDE + 1];
    for (i, c) in children.enumerate() {
        places[i] = Some(i);
        costs[i] = std::array::from_fn(|place| {
            let sign = |axis: usize| if place >> axis & 1 == 0 { 1.0 } else { -1.0 };
            c.dot(Vec3::new(sign(0), sign(1), sign(2)))
        });
    }
    // Swapping two at a time gets close enough to the best order.
    let cost = |child: Option<usize>, place: usize| costs[child.unwrap_or(WIDE)][place];
    for _ in 0..WIDE {
        let mut better = false;
        for a in 0..WIDE {
            for b in a + 1..WIDE {
                let (x, y) = (places[a], places[b]);
                let (now, then) = (cost(x, a) + cost(y, b), cost(x, b) + cost(y, a));
                if then < now - 1e-6 {
                    places.swap(a, b);
                    better = true;
                }
            }
        }
        if !better {
            break;
        }
    }
    places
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
    fn check(
        nodes: &[Node],
        at: usize,
        sorted: &[[Vec3; 3]],
        seen: &mut [bool],
        around: &mut Vec<(Vec3, Vec3)>,
    ) -> u32 {
        let n = nodes[at];
        let (mut deepest, mut next) = (0, n.nodes as usize);
        for place in 0..WIDE {
            let corner = |planes: &[[u8; WIDE]; 3]| {
                Vec3::from(std::array::from_fn(|axis| {
                    let step = f32::from_bits((n.steps[axis] as u32) << 23);
                    n.origin[axis] + planes[axis][place] as f32 * step
                }))
            };
            around.push((corner(&n.min), corner(&n.max)));
            let (meta, bits) = (n.meta[place], n.meta[place] >> 5);
            if n.inner >> place & 1 == 1 {
                assert_eq!(meta, 0b001_11000 + place as u8);
                deepest = deepest.max(check(nodes, next, sorted, seen, around));
                next += 1;
            } else {
                for i in (0..3).filter(|i| bits >> i & 1 == 1) {
                    let i = (n.triangles + (meta & 31) as u32 + i) as usize;
                    assert!(!std::mem::replace(&mut seen[i], true), "in one leaf only");
                    for (min, max) in around.iter() {
                        let inside = |p: &Vec3| p.cmpge(*min).all() && p.cmple(*max).all();
                        assert!(sorted[i].iter().all(inside));
                    }
                }
            }
            around.pop();
        }
        deepest + 1
    }

    fn depth(triangles: &[[Vec3; 3]]) -> u32 {
        let (nodes, order) = build(triangles);
        let sorted: Vec<_> = order.iter().map(|i| triangles[*i as usize]).collect();
        let mut seen = vec![false; triangles.len()];
        let depth = check(&nodes, 0, &sorted, &mut seen, &mut Vec::new());
        assert!(seen.iter().all(|s| *s), "nothing is lost");
        depth
    }

    #[test]
    fn a_node_is_as_small_as_the_shader_expects() {
        assert_eq!(size_of::<Node>(), 80);
    }

    #[test]
    fn children_are_where_rays_look_for_them() {
        let corner = |i: usize| {
            let side = |axis: usize| if i >> axis & 1 == 0 { -1.0 } else { 1.0 };
            Vec3::new(side(0), side(1), side(2))
        };
        let shuffled = [3, 6, 0, 5, 1, 7, 2, 4];
        let places = arrange(shuffled.into_iter().map(corner));
        assert_eq!(places.map(|c| shuffled[c.unwrap()]), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn every_triangle_is_in_the_tree_once() {
        let at = |i: usize| {
            let p = Vec3::new((i * 37 % 101) as f32, (i * 53 % 89) as f32, (i * 71 % 97) as f32);
            [p, p + Vec3::X, p + Vec3::Y]
        };
        for n in [0, 1, 2, 4, 5, 3000] {
            depth(&(0..n).map(at).collect::<Vec<_>>());
        }
    }

    #[test]
    fn awkward_triangles_do_not_make_it_too_deep() {
        let same = vec![[Vec3::ZERO, Vec3::X, Vec3::Y]; 5000];
        assert!(depth(&same) <= STACK);
        // Ever smaller ones, where each cut only splits off a few.
        let shrinking: Vec<_> = (0..5000)
            .map(|i| {
                let p = Vec3::splat(0.98f32.powi(i));
                [p, p * 1.001, p + Vec3::X * p.x * 0.001]
            })
            .collect();
        assert!(depth(&shrinking) <= STACK);
    }
}
