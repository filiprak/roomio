//! Turns panoramas from <https://polyhaven.com/hdris> into the photos of the
//! surroundings in `assets/`. Takes a folder with the 4K `.hdr` files named in
//! `PHOTOS`, such as `meadow_2.hdr`.
use anyhow::{Context, Result};
use glam::Vec3;
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use std::f32::consts::{PI, TAU};
use std::path::Path;

/// Has to match `outside.rs`.
const BRIGHTEST: f32 = 16.0;
const CURVE: f32 = 2.6;

const PHOTOS: [(&str, &str); 15] = [
    ("open-day", "meadow_2"),
    ("open-evening", "grasslands_sunset"),
    ("open-night", "moonlit_golf"),
    ("garden-day", "suburban_garden"),
    ("garden-evening", "park_bench"),
    ("garden-night", "ladybrand_heritage_house"),
    ("city-day", "urban_street_04"),
    ("city-evening", "sunset_jhbcentral"),
    ("city-night", "hansaplatz"),
    ("sea-day", "spiaggia_di_mondello"),
    ("sea-evening", "umhlanga_sunrise"),
    ("sea-night", "jongersfontein_night"),
    ("hills-day", "alps_field"),
    ("hills-evening", "champagne_castle_1"),
    ("hills-night", "qwantani_night"),
];

fn main() -> Result<()> {
    let from = std::env::args().nth(1).context("which folder are the .hdr files in?")?;
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for (name, source) in PHOTOS {
        let image = image::open(Path::new(&from).join(format!("{source}.hdr")))?.into_rgb32f();
        let (w, h) = image.dimensions();
        let pixels: Vec<Vec3> = image.pixels().map(|p| Vec3::from(p.0)).collect();
        let up = |y: u32| (0.5 - (y as f32 + 0.5) / h as f32) * PI;
        let light = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));

        // Most of what one sees from a window is close to the horizon.
        let (mut sum, mut count) = (0.0, 0.0);
        for (i, c) in pixels.iter().enumerate() {
            if up(i as u32 / w).abs() < 0.5 {
                sum += light(*c).min(200.0).ln_1p();
                count += 1.0;
            }
        }
        let typical: f32 = (sum / count as f32).exp_m1();
        // The sun is added by the program, so it must not be in the photo too.
        // Where it was goes to the middle.
        let mut toward = glam::Vec2::ZERO;
        for (i, c) in pixels.iter().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            if up(y) > 0.0 {
                let around = (x as f32 + 0.5) / w as f32 * TAU;
                let strong = (light(*c) / typical).min(1e4).powi(2) * up(y).cos();
                toward += glam::Vec2::from_angle(around) * strong;
            }
        }
        let sun = (toward.to_angle() / TAU * w as f32).rem_euclid(w as f32) as u32;
        let mut average = 0.0;
        let at = |x: u32, y: u32| {
            let c = pixels[(y * w + x) as usize] / typical;
            let most = c.max_element();
            c * (BRIGHTEST / most.max(BRIGHTEST))
        };
        let mut bytes = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = at((x + sun + w / 2) % w, y);
                average += light(c) * up(y).cos() * PI / 2.0 / (w * h) as f32;
                let code = |v: f32| ((v / BRIGHTEST).powf(1.0 / CURVE) * 255.0 + 0.5) as u8;
                bytes.extend([code(c.x), code(c.y), code(c.z)]);
            }
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 86).encode(
            &bytes,
            w,
            h,
            ExtendedColorType::Rgb8,
        )?;
        println!("{name}: {source}, {} KB, sun at {sun}, average {average:.2}", out.len() / 1000);
        std::fs::write(to.join(format!("{name}.jpg")), out)?;
    }
    Ok(())
}
