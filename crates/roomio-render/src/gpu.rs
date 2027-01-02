use anyhow::{Context, Result};
use roomio_core::{Surroundings, Time};
use roomio_io::Scene;
use std::sync::{Arc, Mutex, PoisonError, mpsc};

/// Byte order matches what GPUI paints, so frames need no conversion.
pub const OUTPUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// A finished picture: tightly packed BGRA, 8 bits per channel, sRGB.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Frame {
    /// The same picture in RGBA order, for image files.
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = self.bgra.clone();
        out.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        out
    }

    /// The same picture in another size.
    pub fn scaled(&self, width: u32, height: u32) -> Self {
        // For each pixel of the new picture: two of the old, and how much of the second.
        let steps = |new: u32, old: u32| -> Vec<(usize, usize, u32)> {
            (0..new)
                .map(|i| {
                    let at = (i as f32 + 0.5) * old as f32 / new as f32 - 0.5;
                    let at = at.clamp(0.0, (old - 1) as f32);
                    let low = at as usize;
                    (low, (low + 1).min(old as usize - 1), (at.fract() * 256.0) as u32)
                })
                .collect()
        };
        let (columns, rows) = (steps(width, self.width), steps(height, self.height));
        let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
        for (top, bottom, down) in rows {
            let line = |y: usize| &self.bgra[y * self.width as usize * 4..];
            let (top, bottom) = (line(top), line(bottom));
            for &(left, right, along) in &columns {
                for c in 0..4 {
                    let mix = |l: &[u8]| {
                        l[left * 4 + c] as u32 * (256 - along) + l[right * 4 + c] as u32 * along
                    };
                    bgra.push(((mix(top) * (256 - down) + mix(bottom) * down) >> 16) as u8);
                }
            }
        }
        Self { width, height, bgra }
    }

    /// A picture on the way from this one, at 0, to another of the same size, at 1.
    pub fn mixed(&self, other: &Self, part: f32) -> Self {
        let part = (part.clamp(0.0, 1.0) * 256.0) as u32;
        let mix = |(a, b): (&u8, &u8)| ((*a as u32 * (256 - part) + *b as u32 * part) >> 8) as u8;
        Self { bgra: self.bgra.iter().zip(&other.bgra).map(mix).collect(), ..*self }
    }
}

/// Copies share the same device.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    /// The last photo of the surroundings, as both renderers show the same.
    outside: Arc<Mutex<Option<(Surroundings, Time, wgpu::TextureView)>>>,
}

impl Gpu {
    /// Opens the fastest graphics device, without needing a display.
    pub fn new() -> Result<Self> {
        pollster::block_on(async {
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .context("no graphics device found; 3D needs Vulkan, Metal or DirectX 12")?;
            let info = adapter.get_info();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("roomio"),
                    required_limits: adapter.limits(),
                    ..Default::default()
                })
                .await
                .with_context(|| format!("could not open {}", info.name))?;
            Ok(Self { device, queue, name: info.name, outside: Default::default() })
        })
    }

    /// A photo of everything around a home.
    pub(crate) fn outside(&self, scene: &Scene) -> Result<wgpu::TextureView> {
        let (place, time) = (scene.surroundings, scene.sun.time());
        let mut last = self.outside.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((p, t, view)) = &*last
            && (*p, *t) == (place, time)
        {
            return Ok(view.clone());
        }
        let view = crate::outside::load(&self.device, &self.queue, place, time)?;
        *last = Some((place, time, view.clone()));
        Ok(view)
    }
}

/// An offscreen image that can be rendered to and read back. The read-back
/// buffer is reused, which matters when frames are produced continuously.
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    stride: u32,
}

impl Target {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Self {
        let max = gpu.device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, max), height.clamp(1, max));
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("output"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OUTPUT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read-back"),
            size: stride as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        Self { width, height, texture, view, buffer, stride }
    }

    /// Submits `encoder`, waits for it and returns the finished pixels.
    pub fn finish(&self, gpu: &Gpu, mut encoder: wgpu::CommandEncoder) -> Result<Frame> {
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride),
                    rows_per_image: None,
                },
            },
            self.texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        self.buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv().context("graphics device stopped responding")??;
        let row = self.width as usize * 4;
        let mut bgra = Vec::with_capacity(row * self.height as usize);
        {
            let mapped = self.buffer.get_mapped_range(..)?;
            for line in mapped.chunks_exact(self.stride as usize) {
                bgra.extend_from_slice(&line[..row]);
            }
        }
        self.buffer.unmap();
        Ok(Frame { width: self.width, height: self.height, bgra })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_can_be_scaled_and_mixed() {
        let plain = |width, height, v| Frame {
            width,
            height,
            bgra: vec![v; (width * height * 4) as usize],
        };
        let small = Frame { bgra: [[0; 4], [200; 4]].concat(), ..plain(2, 1, 0) };
        let large = small.scaled(8, 3);
        assert_eq!((large.width, large.height, large.bgra.len()), (8, 3, 96));
        assert_eq!((large.bgra[0], large.bgra[31]), (0, 200));
        assert!(large.bgra[..32].is_sorted());
        assert_eq!(small.scaled(2, 1).bgra, small.bgra);

        let (black, white) = (plain(3, 2, 0), plain(3, 2, 255));
        assert_eq!(black.mixed(&white, 0.0).bgra, black.bgra);
        assert_eq!(black.mixed(&white, 1.0).bgra, white.bgra);
        assert_eq!(black.mixed(&white, 0.5).bgra[0], 127);
    }
}
