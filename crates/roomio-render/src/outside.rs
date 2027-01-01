//! Paints what is around a home: sky, and what stands in front of it. One
//! picture of all directions, made for the light of the moment. The ground close
//! by is drawn by the shaders, so that it moves right when one walks.

use crate::renderer::{Daylight, daylight};
use glam::{Vec2, Vec3};
use roomio_core::Surroundings;
use roomio_io::Scene;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use wgpu::util::DeviceExt;

const WIDTH: u32 = 3072;
const HEIGHT: u32 = 768;

/// How ground looks: its colour, how uneven it is, and how soon it gives way to
/// the painted distance (per metre).
pub(crate) struct Ground {
    pub color: Vec3,
    pub grain: f32,
    pub fade: f32,
}

pub(crate) fn ground(kind: Surroundings) -> Ground {
    let (color, grain, fade) = match kind {
        Surroundings::Open => (Vec3::ONE, 0.0, 0.012),
        Surroundings::Garden => (Vec3::new(0.19, 0.28, 0.10), 0.9, 0.03),
        Surroundings::City => (Vec3::new(0.50, 0.50, 0.51), 0.25, 0.03),
        Surroundings::Sea => (Vec3::new(1.0, 0.88, 0.68), 0.25, 0.05),
        Surroundings::Hills => (Vec3::new(0.25, 0.31, 0.13), 0.9, 0.02),
    };
    Ground { color, grain, fade }
}

/// How bright to show the view from a window. By day it is dimmed: eyes adapt to
/// it, while in a picture it would only be white.
pub(crate) fn glare(scene: &Scene) -> f32 {
    if scene.lamps.is_empty() { 0.2 } else { 1.0 }
}

pub(crate) fn paint(
    d: &wgpu::Device,
    queue: &wgpu::Queue,
    kind: Surroundings,
    sun: Vec3,
) -> wgpu::TextureView {
    let scene = Painter { kind, sun, light: daylight(sun.y), ground: ground(kind) };
    let mut pixels = vec![Vec3::ZERO; (WIDTH * HEIGHT) as usize];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows = (HEIGHT as usize).div_ceil(threads);
    std::thread::scope(|s| {
        for (i, part) in pixels.chunks_mut(rows * WIDTH as usize).enumerate() {
            let scene = &scene;
            s.spawn(move || {
                for (j, pixel) in part.iter_mut().enumerate() {
                    let (x, y) = (j as u32 % WIDTH, j as u32 / WIDTH + (i * rows) as u32);
                    let u = (x as f32 + 0.5) / WIDTH as f32;
                    // More rows near the horizon, where there is more to see.
                    let v = 1.0 - (y as f32 + 0.5) / HEIGHT as f32 * 2.0;
                    *pixel = scene.look((u - 0.5) * TAU, v * v.abs() * FRAC_PI_2);
                }
            });
        }
    });
    let mut bytes: Vec<u8> = Vec::new();
    let (mut level, mut w, mut h) = (pixels, WIDTH as usize, HEIGHT as usize);
    let mut levels = 0;
    loop {
        for p in &level {
            bytes.extend([p.x, p.y, p.z, 1.0].map(half).map(u16::to_le_bytes).as_flattened());
        }
        levels += 1;
        if h == 3 {
            break;
        }
        let at = |x: usize, y: usize| level[y * w + x];
        level = (0..w * h / 4)
            .map(|i| {
                let (x, y) = (i % (w / 2) * 2, i / (w / 2) * 2);
                (at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4.0
            })
            .collect();
        (w, h) = (w / 2, h / 2);
    }
    d.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("outside"),
            size: wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &bytes,
    )
    .create_view(&Default::default())
}

/// A 16 bit float, for numbers from 0 to 65504.
fn half(v: f32) -> u16 {
    if v < 6.2e-5 {
        return 0;
    }
    ((v.min(65504.0).to_bits() >> 13) - (112 << 10)) as u16
}

struct Painter {
    kind: Surroundings,
    sun: Vec3,
    light: Daylight,
    ground: Ground,
}

impl Painter {
    /// Light from a compass direction and height above the horizon, in radians.
    fn look(&self, around: f32, up: f32) -> Vec3 {
        let d = Vec3::new(around.sin() * up.cos(), up.sin(), -around.cos() * up.cos());
        let land = match self.kind {
            Surroundings::Open => None,
            Surroundings::Garden => self.garden(d, around, up),
            Surroundings::City => self.city(around, up),
            Surroundings::Sea => self.sea(d, up),
            Surroundings::Hills => self.hills(d, up),
        };
        land.unwrap_or_else(|| if up < 0.0 { self.flat() } else { self.sky(d) })
    }

    fn flat(&self) -> Vec3 {
        self.light.ground * self.ground.color * 1.1
    }

    fn sky(&self, d: Vec3) -> Vec3 {
        let sky = self.light.sky;
        let horizon = sky.lerp(Vec3::splat(sky.element_sum() / 3.0), 0.5) * 1.5;
        let mut color = horizon.lerp(sky * 1.3, smoothstep(0.0, 0.5, d.y));
        // Sunset: warm near the horizon, most of all where the sun is.
        let low = smoothstep(-0.2, 0.0, self.sun.y) * (1.0 - smoothstep(0.08, 0.35, self.sun.y));
        let toward =
            d.with_y(0.0).normalize_or_zero().dot(self.sun.with_y(0.0).normalize_or_zero());
        let band = (-d.y.max(0.0) * 5.0).exp() * low;
        color = color.lerp(Vec3::new(0.85, 0.42, 0.20), band * (0.35 + 0.35 * toward));
        color += Vec3::new(1.0, 0.45, 0.15) * (band * toward.max(0.0).powi(6) * 0.9);
        // Night: some stars.
        let night = 1.0 - smoothstep(-0.25, -0.1, self.sun.y);
        if night > 0.0 && d.y > 0.0 {
            let cell = (d * 160.0).floor();
            let star = hash(cell.x as i32, cell.y as i32, cell.z as i32);
            let off = (d * 160.0 - cell - 0.5).length();
            if star > 0.996 && off < 0.35 {
                color += Vec3::splat(0.35 * night * (1.0 - off / 0.35));
            }
        }
        color
    }

    /// A surface far away. What lies opposite to the sun is lit by it.
    fn lit(&self, albedo: Vec3, d: Vec3, distance: f32) -> Vec3 {
        let facing = 0.5 - 0.5 * d.with_y(0.0).normalize_or_zero().dot(self.sun);
        let sky = self.light.sky + self.light.ground * 0.3;
        let color = albedo * (sky * 0.75 + self.light.sun_color * 0.27 * facing);
        // Air makes distant things pale.
        let haze = 1.0 - (-distance / 6000.0).exp();
        color.lerp(self.sky(Vec3::new(d.x, 0.02, d.z)), haze)
    }

    /// A lawn with a hedge, trees behind it, and bushes in between.
    fn garden(&self, d: Vec3, around: f32, up: f32) -> Option<Vec3> {
        let ring = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        let leaves = |scale: f32| fbm(ring * scale + Vec3::Y * up * scale, 4);
        // (distance, top, roughness of the top, colour)
        let hedge = 0.055 + 0.010 * fbm(ring * 60.0, 3);
        if up < 0.0 {
            return None;
        }
        if up < hedge {
            let shade = 0.35 + 1.1 * leaves(150.0) * (0.5 + 0.5 * up / hedge);
            let flowers = noise(Vec3::new(ring.x * 210.0, up * 210.0, ring.z * 210.0));
            let bed = up < 0.022 + 0.010 * noise(ring * 30.0);
            let mut albedo = Vec3::new(0.10, 0.20, 0.06) * shade;
            if bed && flowers > 0.72 {
                let pick = noise(ring * 25.0);
                albedo = if pick > 0.55 {
                    Vec3::new(0.75, 0.25, 0.35)
                } else if pick > 0.42 {
                    Vec3::new(0.85, 0.80, 0.70)
                } else {
                    Vec3::new(0.55, 0.35, 0.70)
                };
            }
            return Some(self.lit(albedo, d, 12.0));
        }
        // Trees: round crowns in two rows, each with its own size and green.
        for (row, count, size, distance) in [(1, 15.0f32, 0.13f32, 25.0), (2, 31.0, 0.07, 60.0)] {
            let place = (around / TAU + 0.5) * count;
            for i in [-1.0, 0.0, 1.0] {
                let n = place.floor() + i;
                let id = n.rem_euclid(count) as i32;
                let (a, b, c) = (hash(id, row, 1), hash(id, row, 2), hash(id, row, 3));
                if hash(id, row, 4) < 0.35 {
                    continue;
                }
                let size = size * (0.65 + 0.6 * a);
                let x = (place - n - 0.3 - 0.4 * b) / count * TAU;
                let middle = hedge + size * 0.75;
                let p = Vec2::new(x / size, (up - middle) / (size * 1.05));
                let edge = 0.78 + 0.5 * leaves(28.0 / size * 0.17) - 0.18 * leaves(190.0);
                if p.length() < edge {
                    // Lighter on top, with dark gaps between the leaves.
                    let shade = (0.30 + 0.55 * leaves(110.0) + 0.35 * p.y).max(0.08);
                    let green = Vec3::new(0.10 + 0.10 * c, 0.24, 0.06 + 0.03 * c);
                    return Some(self.lit(green * shade * 1.5, d, distance));
                }
                if x.abs() < size * 0.05 && up < middle {
                    return Some(self.lit(Vec3::new(0.10, 0.07, 0.05), d, distance));
                }
            }
        }
        None
    }

    /// Blocks along a street, with windows that light up in the evening.
    fn city(&self, around: f32, up: f32) -> Option<Vec3> {
        let d = Vec3::new(around.sin(), 0.0, -around.cos());
        if up < 0.0 {
            return None;
        }
        let dark = 1.0 - smoothstep(-0.05, 0.12, self.sun.y);
        for (row, count, distance) in [(1, 26.0f32, 30.0f32), (2, 44.0, 90.0), (3, 70.0, 260.0)] {
            let place = (around / TAU + 0.5) * count;
            let (id, x) = (place.floor() as i32, place.fract());
            let (a, b, c) = (hash(id, row, 7), hash(id, row, 8), hash(id, row, 9));
            // Streets leave gaps in the first row.
            if row == 1 && a < 0.28 {
                continue;
            }
            let floors = [3.0, 7.0, 18.0][row as usize - 1]
                + (b * [4.0, 9.0, 26.0][row as usize - 1]).floor();
            let height = up.tan() * distance;
            if height > floors * 3.1 + 0.8 {
                continue;
            }
            let wall = [
                Vec3::new(0.62, 0.52, 0.40),
                Vec3::new(0.50, 0.28, 0.20),
                Vec3::new(0.60, 0.60, 0.58),
                Vec3::new(0.38, 0.41, 0.45),
                Vec3::new(0.70, 0.64, 0.54),
            ][(c * 4.99) as usize];
            let side = if x < 0.02 { 0.6 } else { 1.0 };
            let mut color = self.lit(wall * side, d, distance * 4.0);
            let columns = (TAU / count * distance / 2.4).round().max(2.0);
            let (fx, fy) = ((x * columns).fract(), (height / 3.1).fract());
            let (column, floor) = ((x * columns) as i32, (height / 3.1) as i32);
            if (0.25..0.75).contains(&fx) && (0.28..0.78).contains(&fy) && height < floors * 3.1 {
                let on = hash(id * 101 + column, floor * 7 + row, 4) < 0.45;
                // Glass shows the sky, curtains make it uneven.
                let glass = self.sky(Vec3::new(-d.x, 0.35, -d.z)) * 0.30;
                color = glass * (0.6 + 0.6 * hash(column, floor, id));
                if on {
                    let warm = 0.55 + 0.45 * hash(column, floor, id + 1);
                    color += Vec3::new(1.0, 0.68, 0.36) * (dark * warm * 0.7);
                }
            }
            return Some(color);
        }
        None
    }

    /// Water up to the horizon behind a beach.
    fn sea(&self, d: Vec3, up: f32) -> Option<Vec3> {
        if up >= 0.0 {
            // A few islands.
            let ring = d.with_y(0.0).normalize_or_zero();
            let top = 0.05 * (fbm(ring * 3.0 + 5.0, 5) - 0.52);
            return (up < top).then(|| self.lit(Vec3::new(0.14, 0.18, 0.12), d, 7000.0));
        }
        if up < -0.11 {
            return None;
        }
        let distance = 1.6 / -up.min(-0.002);
        let ring = d.with_y(0.0).normalize_or_zero() * distance;
        // Waves are drawn out sideways when seen at such a low angle.
        let wave = fbm(ring * Vec3::new(0.9, 1.0, 0.9), 4) - 0.5;
        let mirror = self.sky(Vec3::new(d.x, 0.10 + 0.25 * wave.abs(), d.z));
        let deep = self.lit(Vec3::new(0.03, 0.14, 0.17), d, 0.0);
        let far = smoothstep(15.0, 300.0, distance);
        let mut color = deep.lerp(mirror, 0.30 + 0.35 * far) * (1.0 + 0.7 * wave * (1.0 - far));
        // Surf, where the water meets the sand.
        let edge = smoothstep(-0.095, -0.11, up + 0.012 * wave);
        color = color.lerp(self.lit(Vec3::splat(0.85), d, 0.0), edge * 0.8);
        Some(color)
    }

    /// Meadows, woods and mountains behind each other.
    fn hills(&self, d: Vec3, up: f32) -> Option<Vec3> {
        let ring = d.with_y(0.0).normalize_or_zero();
        if up < 0.0 {
            return None;
        }
        let at = ring + Vec3::Y * up;
        let near = 0.01 + 0.06 * fbm(ring * 2.2 + 9.0, 3);
        let woods = 0.02 + 0.16 * fbm(ring * 2.6 + 3.0, 3) + 0.008 * fbm(ring * 160.0, 2);
        let peaks = 0.05 + 0.42 * (1.0 - (2.0 * fbm(ring * 3.1, 7) - 1.0).abs() * 1.9).max(0.0);
        if up < near {
            let shade = 0.7 + 0.6 * fbm(at * 40.0, 4);
            return Some(self.lit(Vec3::new(0.19, 0.25, 0.09) * shade, d, 200.0));
        }
        if up < woods {
            let shade = 0.4 + 1.1 * fbm(at * 170.0, 3);
            return Some(self.lit(Vec3::new(0.07, 0.14, 0.06) * shade, d, 900.0));
        }
        if up < peaks {
            let rough = fbm(at * Vec3::new(22.0, 30.0, 22.0), 6);
            let snow = smoothstep(0.20, 0.26, up + 0.25 * (rough - 0.5));
            let rock = Vec3::new(0.24, 0.24, 0.26).lerp(Vec3::splat(0.85), snow);
            return Some(self.lit(rock * (0.35 + 1.25 * rough), d, 3500.0));
        }
        None
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A number from 0 to 1 that looks like chance.
fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343)
        ^ (y as u32).wrapping_mul(0xd8163841)
        ^ (z as u32).wrapping_mul(0xcb1ab31f);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a2d39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Smooth chance, from 0 to 1.
fn noise(p: Vec3) -> f32 {
    let low = p.floor();
    let f = p - low;
    let f = f * f * (3.0 - 2.0 * f);
    let (x, y, z) = (low.x as i32, low.y as i32, low.z as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let line = |y, z| mix(hash(x, y, z), hash(x + 1, y, z), f.x);
    let face = |z| mix(line(y, z), line(y + 1, z), f.y);
    mix(face(z), face(z + 1), f.z)
}

/// Noise with finer noise on top, from 0 to 1.
fn fbm(mut p: Vec3, octaves: u32) -> f32 {
    let (mut sum, mut part, mut total) = (0.0, 1.0, 0.0);
    for _ in 0..octaves {
        sum += noise(p) * part;
        total += part;
        part *= 0.5;
        p = p * 2.03 + Vec3::splat(PI);
    }
    sum / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_are_right() {
        for (v, bits) in [(0.0, 0), (1.0, 0x3c00), (0.5, 0x3800), (2.0, 0x4000), (1e9, 0x7bff)] {
            assert_eq!(half(v), bits, "{v}");
        }
    }

    #[test]
    fn every_place_gets_dark_at_night() {
        let sun =
            |degrees: f32| Vec3::new(degrees.to_radians().cos(), degrees.to_radians().sin(), 0.0);
        for kind in Surroundings::ALL {
            let sum = |sun: Vec3| -> f32 {
                let p = Painter { kind, sun, light: daylight(sun.y), ground: ground(kind) };
                (0..400)
                    .map(|i| p.look((i % 20) as f32 / 20.0 * TAU, (i / 20) as f32 / 14.0 - 0.3))
                    .inspect(|c| assert!(c.is_finite() && c.min_element() >= 0.0, "{kind:?} {c}"))
                    .map(|c| c.element_sum())
                    .sum()
            };
            assert!(sum(sun(42.0)) > 4.0 * sum(sun(-20.0)), "{kind:?}");
        }
    }
}
