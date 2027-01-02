//! What is around a home: photos of all directions, one for each place and time
//! of day. See `assets/README.md` for how they are stored.

use anyhow::{Context, Result};
use glam::Vec3;
use roomio_core::{Surroundings, Time};
use roomio_io::Scene;
use wgpu::util::DeviceExt;

const BRIGHTEST: f32 = 16.0;
const CURVE: f32 = 2.6;
/// As good as no light, but the view from a window can still be seen by it.
const MIN_SKY: f64 = 1e-3;

fn photo(place: Surroundings, time: Time) -> &'static [u8] {
    macro_rules! photo {
        ($name:literal) => {
            include_bytes!(concat!("../assets/", $name, ".jpg"))
        };
    }
    use Surroundings::*;
    use Time::*;
    match (place, time) {
        (Open, Day) => photo!("open-day"),
        (Open, Evening) => photo!("open-evening"),
        (Open, Night) => photo!("open-night"),
        (Garden, Day) => photo!("garden-day"),
        (Garden, Evening) => photo!("garden-evening"),
        (Garden, Night) => photo!("garden-night"),
        (City, Day) => photo!("city-day"),
        (City, Evening) => photo!("city-evening"),
        (City, Night) => photo!("city-night"),
        (Sea, Day) => photo!("sea-day"),
        (Sea, Evening) => photo!("sea-evening"),
        (Sea, Night) => photo!("sea-night"),
        (Hills, Day) => photo!("hills-day"),
        (Hills, Evening) => photo!("hills-evening"),
        (Hills, Night) => photo!("hills-night"),
    }
}

/// How bright the photo is, for the light in the sky from 0 to 1.
pub(crate) fn brightness(scene: &Scene, day: f32) -> f32 {
    (0.07 + 0.68 * day) * scene.lighting.skylight.max(MIN_SKY) as f32
}

/// How strong lamps are if they were dimmed on purpose while it is dark. Pictures
/// make up for it. By day, lamps are not what makes a room bright.
pub(crate) fn dimmed(scene: &Scene) -> f32 {
    let strength = if scene.sun.is_low() { scene.lighting.lamplight } else { 1.0 };
    strength.clamp(0.05, 1.0) as f32
}

/// How bright to show the view from a window. By day it is dimmed: eyes adapt to
/// it, while in a picture it would only be white.
/// Compared to how much it lights.
pub(crate) fn glare(scene: &Scene) -> f32 {
    let l = &scene.lighting;
    let seen = if scene.sun.is_low() { dimmed(scene) } else { 0.2 };
    seen * (l.view / l.skylight.max(MIN_SKY)) as f32
}

/// The photo with more and more blurred copies.
pub(crate) fn load(
    d: &wgpu::Device,
    queue: &wgpu::Queue,
    place: Surroundings,
    time: Time,
) -> Result<wgpu::TextureView> {
    let (width, height, mut level) = read(photo(place, time))?;
    let mut bytes: Vec<u8> = Vec::with_capacity(level.len() * 16 / 3);
    let (mut w, mut h) = (width as usize, height as usize);
    let mut levels = 0;
    loop {
        bytes.extend(level.iter().flat_map(|c| pack(*c).to_le_bytes()));
        levels += 1;
        if h <= 8 {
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
    Ok(upload(d, queue, (width, height), levels, &bytes))
}

/// Stands in for a photo: the same light from everywhere.
pub(crate) fn plain(d: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    upload(d, queue, (1, 1), 1, &pack(Vec3::ONE).to_le_bytes())
}

fn upload(
    d: &wgpu::Device,
    queue: &wgpu::Queue,
    (width, height): (u32, u32),
    levels: u32,
    bytes: &[u8],
) -> wgpu::TextureView {
    let texture = d.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("outside"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgb9e5Ufloat,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytes,
    );
    texture.create_view(&Default::default())
}

/// Width, height and light of a photo.
fn read(data: &[u8]) -> Result<(u32, u32, Vec<Vec3>)> {
    let image = image::load_from_memory(data).context("a photo is broken")?.into_rgb8();
    let light: Vec<f32> = (0..256).map(|v| (v as f32 / 255.0).powf(CURVE) * BRIGHTEST).collect();
    let pixels =
        image.as_raw().as_chunks::<3>().0.iter().map(|c| Vec3::from(c.map(|v| light[v as usize])));
    Ok((image.width(), image.height(), pixels.collect()))
}

/// Three numbers of 9 bits that share an exponent.
fn pack(c: Vec3) -> u32 {
    let most = c.max_element().max(1e-5);
    let mut exponent = (most.to_bits() >> 23) as i32 - 126;
    if (most / 2f32.powi(exponent - 9)).round() >= 512.0 {
        exponent += 1;
    }
    let [r, g, b] = (c / 2f32.powi(exponent - 9)).round().to_array().map(|v| v as u32);
    r | g << 9 | b << 18 | ((exponent + 15) as u32) << 27
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_light_is_right() {
        for c in [Vec3::ONE, Vec3::new(0.3, 7.0, 15.99), Vec3::new(0.01, 0.0, 0.002), Vec3::ZERO] {
            let p = pack(c);
            let scale = 2f32.powi((p >> 27) as i32 - 24);
            let back = Vec3::new((p & 511) as f32, (p >> 9 & 511) as f32, (p >> 18 & 511) as f32);
            assert!((back * scale - c).abs().max_element() <= c.max_element() / 500.0, "{c}");
        }
    }

    #[test]
    fn every_place_has_photos_of_about_the_same_brightness() {
        std::thread::scope(|s| {
            for place in Surroundings::ALL {
                for time in Time::ALL {
                    s.spawn(move || {
                        let (w, h, pixels) = read(photo(place, time)).unwrap();
                        assert_eq!((w, h), (4096, 2048));
                        // Near the horizon.
                        let band = &pixels[(w * h / 3) as usize..(w * h / 3 * 2) as usize];
                        let light = band.iter().map(|c| c.y).sum::<f32>() / band.len() as f32;
                        assert!((0.5..2.5).contains(&light), "{place:?} {time:?} {light}");
                    });
                }
            }
        });
    }
}
