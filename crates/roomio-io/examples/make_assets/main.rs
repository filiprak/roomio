//! Makes the example furniture and floor textures in `assets/`. They are
//! generated, so their licence is the program's own.
use glam::{Vec2, Vec3};
use roomio_core::solid::Mesh;
use roomio_io::{Model3d, Surface, glb};

mod kitchen;

/// Adds a box with rounded edges. `c` is its centre, `s` its full size.
fn soft(m: &mut Mesh, c: Vec3, s: Vec3, r: f32) {
    const N: usize = 10;
    let half = s / 2.0;
    let r = r.min(half.min_element());
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    // Denser near the edges, where the rounding happens.
    let knots = |h: f32| -> Vec<f32> {
        let mut v: Vec<f32> = (0..=N / 2)
            .map(|i| {
                -h + r * (1.0 - (i as f32 / (N / 2) as f32 * std::f32::consts::FRAC_PI_2).cos())
            })
            .collect();
        v.extend(v.clone().into_iter().rev().map(|x| -x));
        v
    };
    for i in 0..3 {
        let (u, v) = (axes[(i + 1) % 3], axes[(i + 2) % 3]);
        for side in [-1.0f32, 1.0] {
            let n = axes[i] * side;
            let (us, vs) = (knots(half.dot(u)), knots(half.dot(v)));
            let first = m.positions.len() as u32;
            for &a in &us {
                for &b in &vs {
                    let p = n * half.dot(axes[i]) + u * a + v * b;
                    let core = p.clamp(-half + r, half - r);
                    let normal = (p - core).normalize_or(n);
                    m.positions.push((c + core + normal * r).into());
                    m.normals.push(normal.into());
                    m.uvs.push([a, b]);
                }
            }
            let w = vs.len() as u32;
            for a in 0..us.len() as u32 - 1 {
                for b in 0..w - 1 {
                    let q = first + a * w + b;
                    let t = [[q, q + w, q + w + 1], [q, q + w + 1, q + 1]];
                    for [x, y, z] in t {
                        m.indices.extend(if side > 0.0 { [x, y, z] } else { [x, z, y] });
                    }
                }
            }
        }
    }
}

/// Adds an upright leg, thinner at the bottom.
fn leg(m: &mut Mesh, foot: Vec3, height: f32, bottom: f32, top: f32) {
    const N: u32 = 20;
    let first = m.positions.len() as u32;
    for i in 0..=N {
        let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
        let n = Vec3::new(c, (bottom - top) / height, s).normalize();
        for (r, y) in [(bottom, 0.0), (top, height)] {
            m.positions.push((foot + Vec3::new(c * r, y, s * r)).into());
            m.normals.push(n.into());
            m.uvs.push([i as f32 / N as f32, y]);
        }
    }
    for i in 0..N {
        let q = first + i * 2;
        m.indices.extend([q, q + 1, q + 3, q, q + 3, q + 2]);
    }
}

/// Adds what turning a line around the y axis makes. Points are (radius, height);
/// the outside is to the right when going up.
fn turned(m: &mut Mesh, line: &[(f32, f32)]) {
    const N: u32 = 48;
    for ends in line.windows(2) {
        let first = m.positions.len() as u32;
        let (r, y) = (ends[1].0 - ends[0].0, ends[1].1 - ends[0].1);
        for i in 0..=N {
            let (s, c) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
            for (radius, height) in ends {
                m.positions.push([c * radius, *height, s * radius]);
                m.normals.push(Vec3::new(c * y, -r, s * y).normalize().into());
                m.uvs.push([i as f32 / N as f32, *height]);
            }
        }
        for i in 0..N {
            let q = first + i * 2;
            m.indices.extend([q, q + 1, q + 3, q, q + 3, q + 2]);
        }
    }
}

fn paint(name: &str, color: [f32; 3], roughness: f32, metallic: f32) -> Surface {
    Surface { name: name.into(), color, roughness, metallic, ..Default::default() }
}

fn sofa() -> anyhow::Result<Model3d> {
    let (mut body, mut cushions, mut legs) = (Mesh::default(), Mesh::default(), Mesh::default());
    let v = Vec3::new;
    soft(&mut body, v(0.0, 0.25, 0.0), v(2.06, 0.22, 0.88), 0.03);
    soft(&mut body, v(0.0, 0.45, -0.36), v(2.06, 0.62, 0.18), 0.06);
    for x in [-0.96, 0.96] {
        soft(&mut body, v(x, 0.38, 0.0), v(0.18, 0.48, 0.90), 0.06);
    }
    for i in -1..=1 {
        let x = i as f32 * 0.578;
        soft(&mut cushions, v(x, 0.41, 0.085), v(0.572, 0.17, 0.72), 0.055);
        soft(&mut cushions, v(x, 0.62, -0.20), v(0.56, 0.36, 0.17), 0.075);
    }
    for (x, z) in [(-0.92, -0.36), (0.92, -0.36), (-0.92, 0.36), (0.92, 0.36)] {
        leg(&mut legs, v(x, 0.0, z), 0.15, 0.012, 0.02);
    }
    Model3d::new(vec![
        (body, paint("upholstery", [0.235, 0.27, 0.275], 1.0, 0.0)),
        (cushions, paint("cushions", [0.28, 0.315, 0.32], 1.0, 0.0)),
        (legs, paint("legs", [0.08, 0.04, 0.02], 0.5, 0.0)),
    ])
}

fn table() -> anyhow::Result<Model3d> {
    let (mut top, mut frame) = (Mesh::default(), Mesh::default());
    let v = Vec3::new;
    soft(&mut top, v(0.0, 0.735, 0.0), v(1.6, 0.03, 0.9), 0.006);
    for z in [-0.36, 0.36] {
        soft(&mut frame, v(0.0, 0.69, z), v(1.34, 0.055, 0.022), 0.003);
    }
    for x in [-0.68, 0.68] {
        soft(&mut frame, v(x, 0.69, 0.0), v(0.022, 0.055, 0.72), 0.003);
        for z in [-0.36, 0.36] {
            leg(&mut frame, v(x, 0.0, z), 0.72, 0.014, 0.026);
        }
    }
    Model3d::new(vec![
        (top, paint("oak", [0.42, 0.25, 0.12], 0.4, 0.0)),
        (frame, paint("frame", [0.02, 0.021, 0.023], 0.45, 0.3)),
    ])
}

fn floor_lamp() -> anyhow::Result<Model3d> {
    let (mut stand, mut shade) = (Mesh::default(), Mesh::default());
    let base = [(0.15, 0.0), (0.15, 0.014), (0.144, 0.02), (0.011, 0.022)];
    turned(&mut stand, &base);
    turned(&mut stand, &[(0.011, 0.022), (0.011, 1.45), (0.0, 1.455)]);
    // Cloth with an outside, a thin edge and an inside.
    let (bottom, top) = ((0.22, 1.29), (0.17, 1.6));
    let inner = |(r, y)| (r - 0.003, y);
    turned(&mut shade, &[bottom, top, inner(top), inner(bottom), bottom]);
    let glow = Surface {
        emissive: [1.0, 0.89, 0.78],
        ..paint(roomio_io::SHADE, [0.80, 0.74, 0.64], 1.0, 0.0)
    };
    let metal = paint("stand", [0.02, 0.021, 0.023], 0.4, 0.5);
    Model3d::new(vec![(stand, metal), (shade, glow)])
}

/// White glass with a light in it.
fn opal() -> Surface {
    Surface { emissive: [1.0, 0.89, 0.78], ..paint("glass", [0.85, 0.84, 0.82], 0.25, 0.0) }
}

fn ceiling_lamp() -> anyhow::Result<Model3d> {
    let (mut glass, mut ring) = (Mesh::default(), Mesh::default());
    turned(&mut glass, &[(0.0, 0.0), (0.185, 0.0), (0.196, 0.004), (0.2, 0.014), (0.2, 0.05)]);
    turned(&mut ring, &[(0.2, 0.045), (0.205, 0.045), (0.205, 0.068), (0.0, 0.07)]);
    let metal = paint("ring", [0.75, 0.74, 0.72], 0.5, 0.0);
    Model3d::new(vec![(glass, opal()), (ring, metal)])
}

fn pendant_lamp() -> anyhow::Result<Model3d> {
    const R: f32 = 0.15;
    let mut globe = Mesh::default();
    let arc: Vec<(f32, f32)> = (0..=32)
        .map(|i| (i as f32 / 32.0 * std::f32::consts::PI).sin_cos())
        .map(|(s, c)| (s * R, R - c * R))
        .collect();
    turned(&mut globe, &arc);
    for (p, n) in globe.positions.iter().zip(&mut globe.normals) {
        *n = (Vec3::from(*p) - Vec3::Y * R).normalize().into();
    }
    let (mut holder, mut cord, mut canopy) = (Mesh::default(), Mesh::default(), Mesh::default());
    turned(&mut holder, &[(0.035, 0.29), (0.035, 0.335), (0.022, 0.36), (0.0, 0.362)]);
    turned(&mut cord, &[(0.004, 0.36), (0.004, 0.985)]);
    turned(&mut canopy, &[(0.0, 0.97), (0.05, 0.972), (0.055, 1.0)]);
    let metal = |name| paint(name, [0.02, 0.021, 0.023], 0.4, 0.5);
    Model3d::new(vec![
        (globe, opal()),
        (holder, metal("holder")),
        (cord, metal(roomio_io::CORD)),
        (canopy, metal(roomio_io::CANOPY)),
    ])
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374761393)
        ^ (y as u32).wrapping_mul(668265263)
        ^ seed.wrapping_mul(2246822519);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffffff) as f32 / 0xffffff as f32
}

/// Smooth noise that repeats after `period` cells.
fn noise(p: Vec2, period: (i32, i32), seed: u32) -> f32 {
    let (i, f) = (p.floor(), p.fract_gl());
    let f = f * f * (3.0 - 2.0 * f);
    let at = |dx: i32, dy: i32| {
        hash((i.x as i32 + dx).rem_euclid(period.0), (i.y as i32 + dy).rem_euclid(period.1), seed)
    };
    let (a, b) = (at(0, 0) + (at(1, 0) - at(0, 0)) * f.x, at(0, 1) + (at(1, 1) - at(0, 1)) * f.x);
    a + (b - a) * f.y
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

const PX: u32 = 1024;

fn picture(f: impl Fn(Vec2) -> [f32; 3]) -> image::RgbImage {
    image::RgbImage::from_fn(PX, PX, |x, y| {
        // Four samples keep the thin joints smooth.
        let mut sum = Vec3::ZERO;
        for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            sum += Vec3::from(f(Vec2::new(x as f32 + dx, y as f32 + dy) / PX as f32));
        }
        image::Rgb((sum * 63.75).to_array().map(|v| v.clamp(0.0, 255.0) as u8))
    })
}

/// Eight boards across 1.6 m, two lengths per repeat.
fn oak() -> image::RgbImage {
    picture(|p| {
        let row = (p.y * 8.0).floor();
        let shift = hash(row as i32, 7, 1);
        let along = (p.x + shift).rem_euclid(1.0) * 2.0;
        let board = row as i32 * 2 + along.floor() as i32;
        let (u, v) = (along.fract(), (p.y * 8.0).fract());
        let tone = hash(board, 3, 2);
        let seed = 10 + board as u32;
        let wave = noise(Vec2::new(u * 3.0, v * 2.0), (64, 64), seed);
        let rings = ((v + wave * 0.35) * 26.0 + tone * 20.0).sin() * 0.5 + 0.5;
        let fine = noise(Vec2::new(u * 20.0, v * 90.0), (1024, 1024), seed + 99);
        let base = mix([0.70, 0.53, 0.35], [0.80, 0.64, 0.45], tone);
        let color = mix(base, [0.55, 0.38, 0.23], rings * 0.22 + (fine - 0.35).max(0.0) * 0.35);
        // Joints: 200 mm boards, 800 mm long, gaps of about 1.5 mm.
        let gap = (v.min(1.0 - v) * 200.0).min(u.min(1.0 - u) * 800.0);
        mix([0.28, 0.19, 0.12], color, (gap / 1.1).clamp(0.0, 1.0))
    })
}

/// Two by two stone tiles of 600 mm.
fn tile() -> image::RgbImage {
    picture(|p| {
        let cell = (p * 2.0).floor();
        let f = (p * 2.0).fract_gl();
        let n = cell.x as i32 + cell.y as i32 * 2;
        let cloud: f32 = (0..5)
            .map(|o| {
                let k = 4 << o;
                noise(p * k as f32 + n as f32 * 17.0, (k, k), 40 + o as u32 + n as u32 * 8)
                    / (1 << o) as f32
            })
            .sum::<f32>()
            / 1.94;
        let tone = hash(n, 5, 3) * 0.05;
        let c = mix([0.66, 0.66, 0.64], [0.82, 0.81, 0.78], cloud).map(|v| v + tone - 0.025);
        let edge = f.min(1.0 - f).min_element() * 600.0;
        mix([0.52, 0.52, 0.50], c, ((edge - 1.2) / 1.0).clamp(0.0, 1.0))
    })
}

fn main() -> anyhow::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let models = [
        ("sofa", sofa()?),
        ("table", table()?),
        ("floor-lamp", floor_lamp()?),
        ("ceiling-lamp", ceiling_lamp()?),
        ("pendant-lamp", pendant_lamp()?),
    ];
    for (name, model) in models.into_iter().chain(kitchen::models()?) {
        println!("{name}: {:?} m, {} triangles", model.size, model.triangles());
        std::fs::write(dir.join(format!("{name}.glb")), glb::write_model(&model)?)?;
    }
    oak().save(dir.join("oak.png"))?;
    tile().save(dir.join("tile.png"))?;
    Ok(())
}
