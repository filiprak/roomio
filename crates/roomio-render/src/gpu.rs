use anyhow::{Context, Result};
use glam::Vec3;
use roomio_core::Surroundings;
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
}

/// Copies share the same device.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    /// The last painted surroundings, as both renderers show the same.
    outside: Arc<Mutex<Option<(Surroundings, Vec3, wgpu::TextureView)>>>,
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

    /// A picture of everything around a home, with more and more blurred copies.
    pub(crate) fn outside(&self, scene: &Scene) -> wgpu::TextureView {
        let (kind, sun) = (scene.surroundings, scene.sun_direction());
        let mut last = self.outside.lock().unwrap_or_else(PoisonError::into_inner);
        match &*last {
            Some((k, s, view)) if (*k, *s) == (kind, sun) => view.clone(),
            _ => {
                let view = crate::outside::paint(&self.device, &self.queue, kind, sun);
                *last = Some((kind, sun, view.clone()));
                view
            }
        }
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
