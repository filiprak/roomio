//! Chooses how bright pictures are, like eyes that get used to the light.

use crate::Gpu;
use crate::tracer::bind;
use anyhow::{Context, Result};
use glam::Vec3;
use std::sync::mpsc;

/// How bright the surroundings are in a picture on average, if 1 is white.
const MIDDLE: f32 = 0.42;
/// Limits of what eyes get used to: a small room with a strong lamp, and one that
/// is nearly dark, which should still look dark.
const DARKEST: f32 = 0.05;
const BRIGHTEST: f32 = 24.0;
/// Rows and columns of directions that are averaged before comparing them, so
/// that noise and small bright spots make no difference.
const BLOCK: usize = 8;

pub(crate) struct Meter {
    pipeline: wgpu::ComputePipeline,
    light: wgpu::Buffer,
    sums: wgpu::BindGroup,
    copy: wgpu::Buffer,
}

impl Meter {
    /// Rows and columns of directions to look in.
    pub const SIZE: u32 = 64;

    pub fn new(
        d: &wgpu::Device,
        pipeline: wgpu::ComputePipeline,
        sums_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let buffer = |size: u32, usage| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("meter"),
                size: size as u64 * 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let (all, storage) = (Self::SIZE * Self::SIZE, wgpu::BufferUsages::STORAGE);
        let light = buffer(all, storage | wgpu::BufferUsages::COPY_SRC);
        // The shader shares its layout with others, which write more.
        let unused = [1, 1, 2].map(|size| buffer(size, storage));
        let sums = [&light, &unused[0], &unused[1], &unused[2]].map(|b| b.as_entire_binding());
        Self {
            pipeline,
            sums: bind(d, sums_layout, &sums),
            light,
            copy: buffer(all, wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
        }
    }

    /// Looks around in a model and returns photographic stops. `dimmed` is how
    /// strong light is that was dimmed on purpose, which makes no room dark.
    pub fn read(
        &self,
        gpu: &Gpu,
        model: &wgpu::BindGroup,
        cache: &wgpu::BindGroup,
        dimmed: f32,
    ) -> Result<f32> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, model, &[]);
            pass.set_bind_group(1, &self.sums, &[]);
            pass.set_bind_group(2, cache, &[]);
            pass.dispatch_workgroups(Self::SIZE.div_ceil(8), Self::SIZE.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&self.light, 0, &self.copy, 0, self.copy.size());
        gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        self.copy.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv().context("graphics device stopped responding")??;
        let stops =
            stops(bytemuck::cast_slice(&self.copy.get_mapped_range(..)?), BRIGHTEST / dimmed);
        self.copy.unmap();
        Ok(stops)
    }
}

/// Stops that make light from all around neither too dark nor too bright. Only
/// counts where w is 1.
fn stops(light: &[[f32; 4]], brightest: f32) -> f32 {
    let size = Meter::SIZE as usize;
    let mut blocks = vec![(0.0, 0.0); (size / BLOCK).pow(2)];
    for (i, [r, g, b, there]) in light.iter().enumerate() {
        let bright = Vec3::new(*r, *g, *b).dot(Vec3::new(0.2126, 0.7152, 0.0722));
        if bright.is_finite() {
            let block = &mut blocks[i / size / BLOCK * (size / BLOCK) + i % size / BLOCK];
            *block = (block.0 + bright * there, block.1 + there);
        }
    }
    let (sum, count) = blocks
        .iter()
        .filter(|(_, n)| *n > 0.0)
        .fold((0.0, 0.0), |sums, (b, n)| (sums.0 + (b / n).max(1e-4).ln() * n, sums.1 + n));
    if count == 0.0 {
        return 0.0;
    }
    (MIDDLE / (sum / count).exp()).clamp(DARKEST, brightest).log2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bright_rooms_get_less_exposure_and_windows_do_not_count() {
        let all = (Meter::SIZE * Meter::SIZE) as usize;
        let stops = |light: &[[f32; 4]]| stops(light, BRIGHTEST);
        let even = |b: f32| vec![[b, b, b, 1.0]; all];
        assert!(stops(&even(MIDDLE)).abs() < 1e-3);
        assert!((stops(&even(MIDDLE / 2.0)) - 1.0).abs() < 1e-3);
        let mut window = even(MIDDLE);
        window[..all / 3].fill([50.0, 50.0, 50.0, 0.0]);
        assert!(stops(&window).abs() < 1e-3);
        assert_eq!(stops(&vec![[0.0; 4]; all]), 0.0);
    }
}
