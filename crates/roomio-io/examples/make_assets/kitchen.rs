//! A kitchen of 60 cm units: oak below and at eye level, black around it.
//! Units stand side by side without gaps and reach 3.5 m when stacked.
use crate::{hash, noise, paint, soft, turned};
use glam::{Vec2, Vec3, vec3 as v};
use roomio_core::solid::Mesh;
use roomio_io::{Model3d, Picture, Surface};
use std::sync::Arc;

type Result = anyhow::Result<Model3d>;

/// Half the width of a unit.
const W: f32 = 0.3;
/// Where the doors of deep units end, and how thick they are.
const FRONT: f32 = 0.6;
const DOOR: f32 = 0.018;
/// Space around a door.
const GAP: f32 = 0.002;
const PLINTH: f32 = 0.1;
/// The worktop, from its underside to where things are put down.
const WORKTOP: (f32, f32) = (0.888, 0.9);

/// Adds a box with sharp edges between two corners. Pictures are a metre wide,
/// and upright on its sides.
fn slab(m: &mut Mesh, low: Vec3, high: Vec3) {
    let (center, half) = ((low + high) / 2.0, (high - low) / 2.0);
    for (n, u, t) in [
        (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::NEG_Z),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
    ] {
        let first = m.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = center + (n + u * a + t * b) * half;
            m.positions.push(p.into());
            m.normals.push(n.into());
            // Somewhere else in the wood for each door.
            let shift = Vec2::new(low.y * 3.7 + low.x, low.y * 0.3);
            m.uvs.push((Vec2::new(p.dot(u), -p.dot(t)) + shift).into());
        }
        m.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
}

/// Adds a round tube along a line that stays in the plane x = 0 of `at`.
fn tube(m: &mut Mesh, at: Vec3, line: &[Vec2], radius: f32) {
    const N: u32 = 16;
    let first = m.positions.len() as u32;
    for (i, p) in line.iter().enumerate() {
        let (before, after) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
        let along = (after - before).normalize();
        let side = v(0.0, -along.x, along.y);
        for k in 0..=N {
            let (s, c) = (k as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
            let n = Vec3::X * c + side * s;
            m.positions.push((at + v(0.0, p.y, p.x) + n * radius).into());
            m.normals.push(n.into());
            m.uvs.push([k as f32 / N as f32, i as f32]);
        }
    }
    for i in 0..line.len() as u32 - 1 {
        for k in 0..N {
            let q = first + i * (N + 1) + k;
            m.indices.extend([q, q + N + 1, q + N + 2, q, q + N + 2, q + 1]);
        }
    }
}

/// Oak veneer, a metre wide and high, with upright grain. It has less detail
/// along the grain, where there is none to see.
fn veneer() -> Arc<Picture> {
    const SIZE: (u32, u32) = (1024, 256);
    let image = image::RgbaImage::from_fn(SIZE.0, SIZE.1, |x, y| {
        let p = Vec2::new(x as f32 / SIZE.0 as f32, y as f32 / SIZE.1 as f32);
        let at = |across: i32, along: i32, seed| {
            noise(p * Vec2::new(across as f32, along as f32), (across, along), seed)
        };
        let broad = at(7, 2, 70) * 0.6 + at(19, 3, 71) * 0.4;
        let rings = ((p.x * 24.0 + at(5, 2, 72) * 2.6) * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        let fine = at(170, 5, 73) * 0.6 + at(420, 11, 74) * 0.4;
        let pores = (at(512, 24, 75) - 0.72).max(0.0) * 1.6;
        let grit = hash(x as i32, y as i32, 76) * 0.02;
        let dark = broad * 0.20 + rings * 0.09 + fine * 0.20 + pores * 0.35 + grit;
        let c = Vec3::new(205.0, 158.0, 112.0).lerp(Vec3::new(112.0, 72.0, 42.0), dark);
        let [r, g, b] = c.to_array().map(|v| v.round() as u8);
        image::Rgba([r, g, b, 255])
    });
    Arc::new(Picture { width: SIZE.0, height: SIZE.1, rgba: image.into_raw() })
}

/// The parts of a unit by what they are made of.
#[derive(Default)]
struct Unit {
    oak: Mesh,
    /// Matte black boards, worktops and handles.
    black: Mesh,
    /// Shiny black doors and glass.
    gloss: Mesh,
    /// The dark between and behind doors.
    inside: Mesh,
    steel: Mesh,
    light: Mesh,
}

impl Unit {
    fn model(self) -> Result {
        let oak = Surface { picture: Some(veneer()), ..paint("oak", [1.0; 3], 0.5, 0.0) };
        // Shows like a screen does, but is too weak to light anything.
        let light = paint("display", [0.55, 0.75, 0.9], 0.3, 0.0);
        Model3d::new(vec![
            (self.oak, oak),
            (self.black, paint("black", [0.012, 0.012, 0.013], 0.5, 0.0)),
            (self.gloss, paint("black gloss", [0.006, 0.006, 0.007], 0.08, 0.0)),
            (self.inside, paint("inside", [0.004, 0.004, 0.004], 0.9, 0.0)),
            (self.steel, paint("steel", [0.6, 0.61, 0.62], 0.3, 1.0)),
            (self.light, light),
        ])
    }

    /// The box behind the doors, open to no side.
    fn carcass(&mut self, heights: (f32, f32), front: f32) {
        let (low, high) = heights;
        slab(&mut self.black, v(-W, low, 0.0), v(W, high, front - DOOR - 0.004));
        let z = front - DOOR - 0.004;
        slab(&mut self.inside, v(-W + 0.001, low, z), v(W - 0.001, high, z + 0.002));
    }

    fn plinth(&mut self, width: f32, front: f32) {
        slab(&mut self.black, v(-width, 0.0, 0.0), v(width, PLINTH, front - 0.06));
    }

    /// A tab to pull at, on the upper edge of a door or drawer.
    fn pull(&mut self, x: f32, top: f32, front: f32) {
        let middle = v(x, top - 0.006, front + 0.004);
        soft(&mut self.black, middle, v(0.06, 0.016, 0.02), 0.002);
    }

    /// The same in the lower corner of a door that is high up.
    fn corner_pull(&mut self, bottom: f32, front: f32) {
        let middle = v(W - 0.014, bottom + 0.024, front + 0.004);
        soft(&mut self.black, middle, v(0.02, 0.042, 0.02), 0.002);
    }
}

/// A door or drawer front between two heights, as wide as a unit.
fn door(m: &mut Mesh, heights: (f32, f32), front: f32) {
    let (low, high) = heights;
    slab(m, v(-W + GAP, low + GAP, front - DOOR), v(W - GAP, high - GAP, front));
}

/// A unit under the worktop with a front for each space between `heights`.
fn base(heights: &[f32]) -> Unit {
    let mut u = Unit::default();
    let front = FRONT - 0.015;
    u.plinth(W, front);
    u.carcass((PLINTH, WORKTOP.0), front);
    slab(&mut u.black, v(-W, WORKTOP.0, 0.0), v(W, WORKTOP.1, FRONT));
    for h in heights.windows(2) {
        door(&mut u.oak, (h[0], h[1]), front);
        u.pull(0.0, h[1], front);
    }
    u
}

fn sink() -> Result {
    let mut u = Unit::default();
    let front = FRONT - 0.015;
    let back = front - DOOR - 0.004;
    u.plinth(W, front);
    // Only boards, as the bowl is between them.
    slab(&mut u.black, v(-W, PLINTH, 0.0), v(-W + 0.016, WORKTOP.0, back));
    slab(&mut u.black, v(W - 0.016, PLINTH, 0.0), v(W, WORKTOP.0, back));
    slab(&mut u.black, v(-W + 0.016, PLINTH, 0.0), v(W - 0.016, WORKTOP.0, 0.016));
    slab(&mut u.black, v(-W + 0.016, PLINTH, 0.016), v(W - 0.016, 0.116, back));
    slab(&mut u.inside, v(-W + 0.001, PLINTH, back), v(W - 0.001, WORKTOP.0, back + 0.002));
    door(&mut u.oak, (PLINTH, WORKTOP.0), front);
    u.pull(0.0, WORKTOP.0, front);

    // The worktop goes around the bowl.
    let (x, z) = (0.22, (0.14, 0.52));
    let (low, high) = WORKTOP;
    slab(&mut u.black, v(-W, low, 0.0), v(W, high, z.0));
    slab(&mut u.black, v(-W, low, z.1), v(W, high, FRONT));
    slab(&mut u.black, v(-W, low, z.0), v(-x, high, z.1));
    slab(&mut u.black, v(x, low, z.0), v(W, high, z.1));
    let (bottom, t) = (0.69, 0.004);
    slab(&mut u.black, v(-x - t, bottom - t, z.0 - t), v(x + t, bottom, z.1 + t));
    slab(&mut u.black, v(-x - t, bottom, z.0 - t), v(-x, low, z.1 + t));
    slab(&mut u.black, v(x, bottom, z.0 - t), v(x + t, low, z.1 + t));
    slab(&mut u.black, v(-x, bottom, z.0 - t), v(x, low, z.0));
    slab(&mut u.black, v(-x, bottom, z.1), v(x, low, z.1 + t));
    let mut drain = Mesh::default();
    turned(&mut drain, &[(0.045, 0.0), (0.045, 0.003), (0.035, 0.004), (0.0, 0.002)]);
    add(&mut u.steel, drain, v(0.0, bottom, 0.3));

    // A high tap, whose hose hangs in a holder.
    let foot = v(-0.08, high, 0.08);
    let mut body = Mesh::default();
    turned(&mut body, &[(0.028, 0.0), (0.028, 0.006), (0.022, 0.008), (0.022, 0.10), (0.0, 0.101)]);
    add(&mut u.black, body, foot);
    let radius = 0.085;
    let mut line = vec![Vec2::new(0.0, 0.09), Vec2::new(0.0, 0.2), Vec2::new(0.0, 0.33)];
    line.extend((1..=20).map(|i| {
        let (s, c) = (i as f32 / 20.0 * std::f32::consts::PI).sin_cos();
        Vec2::new(radius - c * radius, 0.33 + s * radius)
    }));
    line.push(Vec2::new(2.0 * radius, 0.27));
    tube(&mut u.black, foot, &line, 0.011);
    let head = Vec2::new(2.0 * radius, 0.0);
    tube(&mut u.black, foot, &[head.with_y(0.29), head.with_y(0.19)], 0.017);
    soft(&mut u.black, foot + v(0.0, 0.25, radius), v(0.012, 0.012, 2.0 * radius), 0.004);
    soft(&mut u.black, foot + v(0.06, 0.06, 0.0), v(0.09, 0.014, 0.014), 0.005);
    u.model()
}

fn add(m: &mut Mesh, part: Mesh, at: Vec3) {
    let first = m.positions.len() as u32;
    m.positions.extend(part.positions.iter().map(|p| <[f32; 3]>::from(Vec3::from(*p) + at)));
    m.normals.extend(part.normals);
    m.uvs.extend(part.uvs);
    m.indices.extend(part.indices.iter().map(|i| i + first));
}

fn wall_cabinet() -> Result {
    let (height, front) = (0.66, 0.37);
    let mut u = Unit::default();
    u.carcass((0.0, height), front);
    door(&mut u.oak, (0.0, height), front);
    u.corner_pull(0.0, front);
    u.model()
}

/// Goes above everything else, as deep as the units below.
fn top_cabinet(vent: bool) -> Result {
    let height = 0.715;
    let mut u = Unit::default();
    u.carcass((0.0, height), FRONT);
    door(&mut u.black, (0.0, height), FRONT);
    if vent {
        for x in [0.20, 0.235] {
            let (low, high) = (v(x, 0.06, FRONT), v(x + 0.012, height - 0.06, FRONT + 0.0005));
            slab(&mut u.inside, low, high);
        }
    } else {
        u.corner_pull(0.0, FRONT);
    }
    u.model()
}

/// Goes on the fridge, which needs air.
fn fridge_cabinet() -> Result {
    let (height, grille) = (0.73, 0.1);
    let mut u = Unit::default();
    u.carcass((0.0, height), FRONT);
    door(&mut u.black, (0.0, grille), FRONT);
    for y in [0.032, 0.058] {
        slab(&mut u.inside, v(-0.2, y, FRONT), v(0.2, y + 0.01, FRONT + 0.0005));
    }
    door(&mut u.black, (grille, height), FRONT);
    u.corner_pull(grille, FRONT);
    u.model()
}

fn fridge() -> Result {
    let (height, depth, split) = (2.045, 0.64, 0.75);
    let mut u = Unit::default();
    let x = W - 0.0025;
    for foot in [-0.25, 0.25] {
        slab(&mut u.inside, v(foot - 0.02, 0.0, 0.5), v(foot + 0.02, 0.05, 0.54));
    }
    slab(&mut u.inside, v(-x + 0.02, 0.0, 0.02), v(x - 0.02, 0.05, 0.48));
    slab(&mut u.black, v(-x, 0.04, 0.0), v(x, height, depth - 0.065));
    slab(&mut u.inside, v(-x + 0.01, 0.05, 0.57), v(x - 0.01, height - 0.01, depth - 0.055));
    for (low, high) in [(0.05, split - 0.006), (split + 0.006, height)] {
        let (middle, size) = ((low + high) / 2.0, high - low);
        soft(&mut u.black, v(0.0, middle, depth - 0.0275), v(2.0 * x, size, 0.055), 0.004);
    }
    u.model()
}

const TALL: f32 = 2.78;

fn pantry() -> Result {
    let mut u = Unit::default();
    u.plinth(W, FRONT);
    u.carcass((PLINTH, TALL), FRONT);
    door(&mut u.gloss, (PLINTH, TALL), FRONT);
    soft(&mut u.black, v(-W + 0.014, 1.1, FRONT + 0.004), v(0.02, 0.06, 0.02), 0.002);
    u.model()
}

/// An oven with a microwave above it, between a drawer and a door.
fn oven_tower() -> Result {
    let mut u = Unit::default();
    u.plinth(W, FRONT);
    u.carcass((PLINTH, TALL), FRONT);
    let (oven, panel, microwave, door_from) = (0.62, 1.115, 1.215, 1.67);
    door(&mut u.gloss, (PLINTH, oven), FRONT);
    u.pull(0.0, oven, FRONT);
    door(&mut u.gloss, (door_from, TALL), FRONT);
    u.corner_pull(door_from, FRONT);

    for (low, high) in [(oven, panel), (panel, microwave), (microwave, door_from)] {
        door(&mut u.gloss, (low, high), FRONT + 0.004);
    }
    let glass = FRONT + 0.004;
    // Windows are a little different from the glass around them.
    for (low, high, x) in [(0.72, 1.02, 0.22), (1.31, 1.54, 0.2)] {
        slab(&mut u.inside, v(-x, low, glass), v(x, high, glass + 0.0004));
    }
    let bar = |m: &mut Mesh, y: f32| {
        soft(m, v(0.0, y, glass + 0.035), v(0.5, 0.014, 0.014), 0.005);
        for x in [-0.23, 0.23] {
            soft(m, v(x, y, glass + 0.016), v(0.014, 0.012, 0.034), 0.003);
        }
    };
    bar(&mut u.black, 1.085);
    bar(&mut u.steel, 1.605);
    for x in [-0.2, 0.2] {
        let mut knob = Mesh::default();
        turned(&mut knob, &[(0.02, 0.0), (0.019, 0.02), (0.0, 0.021)]);
        // Turned around the upright axis, so lay it down to face forward.
        for p in knob.positions.iter_mut().chain(&mut knob.normals) {
            *p = [p[0], -p[2], p[1]];
        }
        add(&mut u.black, knob, v(x, (panel + microwave) / 2.0, glass));
    }
    for (x, y) in [(0.0, (panel + microwave) / 2.0), (0.2, 1.64)] {
        slab(&mut u.light, v(x - 0.018, y - 0.006, glass), v(x + 0.018, y + 0.006, glass + 0.0005));
    }
    u.model()
}

fn backsplash() -> Result {
    let mut u = Unit::default();
    slab(&mut u.black, v(-W, 0.0, 0.0), v(W, 0.56, 0.01));
    u.model()
}

fn led_strip() -> Result {
    let (mut rail, mut strip) = (Mesh::default(), Mesh::default());
    slab(&mut rail, v(-W, 0.004, -0.009), v(W, 0.01, 0.009));
    slab(&mut strip, v(-W, 0.0, -0.007), v(W, 0.004, 0.007));
    let glow =
        Surface { emissive: [0.84, 0.93, 1.0], ..paint("diffuser", [0.85, 0.87, 0.9], 0.6, 0.0) };
    Model3d::new(vec![(rail, paint("rail", [0.6, 0.61, 0.62], 0.4, 0.8)), (strip, glow)])
}

/// Three units of cupboards to the front; room for knees at the back.
fn island() -> Result {
    let mut u = Unit::default();
    let (half, depth, side, knees) = (0.9, 0.9, 0.03, 0.28);
    slab(&mut u.black, v(-half, WORKTOP.0, 0.0), v(half, WORKTOP.1, depth));
    for (low, high) in [(-half, -half + side), (half - side, half)] {
        slab(&mut u.oak, v(low, 0.0, 0.004), v(high, WORKTOP.0, depth - 0.004));
    }
    let inner = half - side;
    slab(&mut u.oak, v(-inner, 0.0, knees), v(inner, WORKTOP.0, knees + DOOR));
    let front = depth - 0.015;
    let behind = front - DOOR - 0.004;
    slab(&mut u.black, v(-inner, 0.0, knees + DOOR), v(inner, PLINTH, front - 0.06));
    slab(&mut u.inside, v(-inner, PLINTH, knees + DOOR), v(inner, WORKTOP.0, behind));
    let wide = 2.0 * inner / 3.0;
    for i in 0..3 {
        let low = -inner + wide * i as f32;
        let (from, to) =
            (v(low + GAP, PLINTH + GAP, front - DOOR), v(low + wide - GAP, 0.886, front));
        slab(&mut u.oak, from, to);
        u.pull(low + wide / 2.0, WORKTOP.0, front);
    }
    u.model()
}

/// Lies on a worktop: black glass with four places to cook.
fn induction_hob() -> Result {
    let (mut glass, mut marks) = (Mesh::default(), Mesh::default());
    let top = 0.006;
    soft(&mut glass, v(0.0, top / 2.0, 0.0), v(0.59, top, 0.52), 0.002);
    for (x, z, radius) in [
        (-0.145, -0.12, 0.09),
        (-0.145, 0.085, 0.105),
        (0.145, -0.12, 0.105),
        (0.145, 0.085, 0.075),
    ] {
        let mut ring = Mesh::default();
        turned(&mut ring, &[(radius, 0.0), (radius - 0.002, 0.0)]);
        add(&mut marks, ring, v(x, top + 0.0003, z));
        for size in [v(0.012, 0.0, 0.001), v(0.001, 0.0, 0.012)] {
            let middle = v(x, top, z);
            slab(&mut marks, middle - size, middle + size + Vec3::Y * 0.0003);
        }
    }
    // Where to touch it, along the front.
    for i in -4..=4 {
        let middle = v(i as f32 * 0.03, top, 0.232);
        let half = v(if i == 0 { 0.008 } else { 0.003 }, 0.0, 0.003);
        slab(&mut marks, middle - half, middle + half + Vec3::Y * 0.0003);
    }
    Model3d::new(vec![
        (glass, paint("black glass", [0.006, 0.006, 0.007], 0.05, 0.0)),
        (marks, paint("marks", [0.35, 0.36, 0.37], 0.5, 0.0)),
    ])
}

pub fn models() -> anyhow::Result<Vec<(&'static str, Model3d)>> {
    Ok(vec![
        ("kitchen-base", base(&[PLINTH, WORKTOP.0]).model()?),
        ("kitchen-drawers", base(&[PLINTH, 0.494, WORKTOP.0]).model()?),
        ("kitchen-hob-drawers", base(&[PLINTH, 0.42, 0.74, WORKTOP.0]).model()?),
        ("kitchen-sink", sink()?),
        ("kitchen-wall", wall_cabinet()?),
        ("kitchen-top", top_cabinet(false)?),
        ("kitchen-top-vent", top_cabinet(true)?),
        ("kitchen-fridge-top", fridge_cabinet()?),
        ("kitchen-pantry", pantry()?),
        ("kitchen-oven", oven_tower()?),
        ("kitchen-backsplash", backsplash()?),
        ("kitchen-island", island()?),
        ("fridge", fridge()?),
        ("induction-hob", induction_hob()?),
        ("led-strip", led_strip()?),
    ])
}
