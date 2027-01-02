//! Lights the surfaces themselves instead of a picture of them, so that the
//! other renderer can show the result from anywhere at once.

use crate::renderer::{FLAT_VERTEX, GpuFlat};
use crate::tracer::{LIGHT, Progress, ROUNDS, Tracer, bind, visible};
use crate::unwrap::{self, Piece};
use anyhow::Result;
use glam::Vec2;
use roomio_core::Id;
use roomio_core::solid::{Mesh, Role};
use roomio_io::{Draw, Kind, Scene};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;

/// Samples after which the light on the surfaces is good enough to end paths
/// there, instead of following them to the end.
const FULL: u32 = 8;

/// An object, and the how many-th part of it.
type Key = (Id, Kind, u32);

/// Light on the surfaces of a scene, except straight from the sun.
#[derive(Clone)]
pub struct Lightmap {
    scene: Arc<Scene>,
    pub(crate) roof: bool,
    /// Light paths followed from each spot.
    pub samples: u32,
    pub(crate) view: wgpu::TextureView,
    meshes: Arc<HashMap<Key, (Arc<Mesh>, GpuFlat)>>,
}

impl Lightmap {
    /// Whether it was made for exactly this scene.
    pub fn is_of(&self, scene: &Arc<Scene>, roof: bool) -> bool {
        Arc::ptr_eq(&self.scene, scene) && self.roof == roof
    }

    /// Meshes with their place in the atlas. A later version of the scene gets
    /// all that did not change shape.
    pub(crate) fn meshes(&self, draws: &[&Draw]) -> Vec<Option<&GpuFlat>> {
        keys(draws.iter().copied())
            .zip(draws)
            .map(|(key, draw)| {
                let (mesh, flat) = self.meshes.get(&key)?;
                (Arc::ptr_eq(mesh, &draw.mesh) || *mesh == draw.mesh).then_some(flat)
            })
            .collect()
    }
}

fn keys<'a>(draws: impl Iterator<Item = &'a Draw>) -> impl Iterator<Item = Key> {
    let mut counts: HashMap<(Id, Kind), u32> = HashMap::new();
    draws.map(move |d| {
        let count = counts.entry((d.object, d.kind)).or_default();
        *count += 1;
        (d.object, d.kind, *count)
    })
}

/// See-through things have no light of their own, and nobody sees the top of a
/// ceiling.
fn takes_light(draw: &Draw) -> bool {
    let top = || draw.mesh.normals.iter().all(|n| n[1] > -0.5);
    draw.surface.alpha >= 1.0 && !(draw.kind == Kind::Shell(Role::Ceiling) && top())
}

pub(crate) struct Baker {
    bake_pipeline: wgpu::ComputePipeline,
    prepare: wgpu::ComputePipeline,
    smooth: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    spots_layout: wgpu::BindGroupLayout,
    /// How far the work in progress is.
    progress: Progress,
    /// Work in progress on the scene that is loaded.
    pub bake: Option<Bake>,
}

pub(crate) struct Bake {
    size: [u32; 2],
    sums: wgpu::BindGroup,
    spots: wgpu::BindGroup,
    rounds: Vec<wgpu::BindGroup>,
    light: Lightmap,
    /// Size of a pixel in metres.
    texel: f32,
    /// Whether `light` holds enough samples to end paths at it.
    ready: bool,
}

impl Bake {
    /// What paths need to end at the surfaces, and the size of a pixel there, or
    /// 0 if it is too early for that.
    pub fn cache(&self) -> (&wgpu::BindGroup, f32) {
        (&self.spots, if self.ready { self.texel } else { 0.0 })
    }
}

impl Baker {
    pub fn new(
        bake_pipeline: wgpu::ComputePipeline,
        [prepare, smooth, finish]: [wgpu::ComputePipeline; 3],
        spots_layout: wgpu::BindGroupLayout,
    ) -> Self {
        let progress = Progress::default();
        Self { bake_pipeline, prepare, smooth, finish, spots_layout, progress, bake: None }
    }
}

impl Tracer {
    /// Lights the surfaces of a scene until there are `enough` samples or `time`
    /// is up. Goes on where the last call for the same scene stopped. Returns
    /// how many samples every spot has.
    pub fn bake(
        &mut self,
        scene: &Arc<Scene>,
        roof: bool,
        enough: u32,
        time: Duration,
    ) -> Result<u32> {
        self.load(scene, roof)?;
        if self.baker.bake.is_none() {
            self.baker.bake = Some(self.start_bake());
            self.baker.progress.restart();
        }
        let begin = Instant::now();
        self.add_light(enough.min(FULL), time)?;
        if enough > FULL && self.baker.progress.samples >= FULL && begin.elapsed() < time {
            if !self.baker.bake.as_ref().is_some_and(|b| b.ready) {
                self.lightmap()?;
            }
            self.add_light(enough, time.saturating_sub(begin.elapsed()))?;
        }
        Ok(self.baker.progress.samples)
    }

    /// The light as it is now, with the remaining noise smoothed out.
    pub fn lightmap(&mut self) -> Result<Option<Lightmap>> {
        if self.baker.bake.is_some() {
            // Ends what was started, or some rows have more samples than others.
            self.add_light(0, Duration::MAX)?;
        }
        let samples = self.baker.progress.samples;
        if let Some(bake) = &mut self.baker.bake {
            bake.ready = samples >= FULL;
        }
        let (Some(bake), Some(model)) = (&self.baker.bake, &self.model) else { return Ok(None) };
        let [width, height] = bake.size;
        self.write_plain_view(model, [width, height, 0, samples.max(1)]);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &model.bind, &[]);
            pass.set_bind_group(1, &bake.sums, &[]);
            let smooth = std::iter::repeat_n(&self.baker.smooth, ROUNDS);
            let steps = std::iter::once(&self.baker.prepare).chain(smooth);
            // The last round wrote what `finish` reads.
            let last = (&self.baker.finish, &bake.rounds[0]);
            for (pipeline, round) in steps.zip(&bake.rounds).chain([last]) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(2, round, &[]);
                pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
            }
        }
        self.gpu.queue.submit([encoder.finish()]);
        Ok(Some(Lightmap { samples, ..bake.light.clone() }))
    }

    fn add_light(&mut self, enough: u32, time: Duration) -> Result<()> {
        let mut progress = std::mem::take(&mut self.baker.progress);
        let bake = self.baker.bake.as_ref().expect("started by bake");
        let model = self.model.as_ref().expect("loaded by bake");
        let [width, height] = bake.size;
        let done = self.run(&mut progress, bake.size, enough, time, |pass, row, sample| {
            self.write_plain_view(model, [width, height, row, sample]);
            pass.set_pipeline(&self.baker.bake_pipeline);
            pass.set_bind_group(0, &model.bind, &[]);
            pass.set_bind_group(1, &bake.sums, &[]);
            pass.set_bind_group(2, &bake.spots, &[]);
        });
        self.baker.progress = progress;
        done
    }

    fn start_bake(&self) -> Bake {
        let model = self.model.as_ref().expect("loaded by bake");
        let d = &self.gpu.device;
        let draws: Vec<&Draw> = visible(&model.scene, model.roof).collect();
        let lit: Vec<_> = keys(draws.iter().copied())
            .zip(draws.iter().zip(&model.sorted))
            .filter(|(_, (draw, _))| takes_light(draw))
            .collect();
        let pieces: Vec<Piece> = lit
            .iter()
            .map(|(_, (draw, triangles))| Piece {
                mesh: &draw.mesh,
                transform: draw.transform,
                flat: matches!(draw.kind, Kind::Shell(_)),
                triangles,
            })
            .collect();
        let atlas = unwrap::unwrap(&pieces);
        let init = |contents: &[u8], usage| {
            d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lightmap"),
                contents,
                usage,
            })
        };
        let meshes = lit
            .iter()
            .zip(&atlas.meshes)
            .filter(|(_, flat)| !flat.indices.is_empty())
            .map(|((key, (draw, _)), flat)| {
                let flat = GpuFlat {
                    vertices: init(
                        bytemuck::cast_slice::<[f32; FLAT_VERTEX], u8>(&flat.vertices),
                        wgpu::BufferUsages::VERTEX,
                    ),
                    indices: init(bytemuck::cast_slice(&flat.indices), wgpu::BufferUsages::INDEX),
                    count: flat.indices.len() as u32,
                };
                (*key, (draw.mesh.clone(), flat))
            })
            .collect();
        let size = [atlas.width, atlas.height];
        let buffer = || {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("light sums"),
                size: size[0] as u64 * size[1] as u64 * 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let view = d
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("lightmap"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: LIGHT,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        // The last one is only for pictures.
        let sums = [buffer(), buffer(), buffer(), init(&[0; 32], wgpu::BufferUsages::STORAGE)];
        let (a, b) = (buffer(), buffer());
        // Round 0 only writes, to b; the others take turns.
        let rounds = (0..=ROUNDS).map(|i| {
            let (before, after) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
            let spacing = [(1u32 << i) >> 1, atlas.texel.to_bits(), 0, 0];
            let spacing = init(bytemuck::bytes_of(&spacing), wgpu::BufferUsages::UNIFORM);
            let resources = [
                before.as_entire_binding(),
                after.as_entire_binding(),
                spacing.as_entire_binding(),
                wgpu::BindingResource::TextureView(&view),
            ];
            bind(d, &self.round_layout, &resources)
        });
        let spots = init(bytemuck::cast_slice(&atlas.spots), wgpu::BufferUsages::STORAGE);
        let mut corners = vec![[Vec2::NEG_ONE; 3]; model.triangles.max(1)];
        atlas.corners.iter().for_each(|(triangle, at)| corners[*triangle as usize] = *at);
        let corners = init(bytemuck::cast_slice(&corners), wgpu::BufferUsages::STORAGE);
        Bake {
            size,
            sums: bind(d, &self.sums_layout, &sums.each_ref().map(|b| b.as_entire_binding())),
            spots: bind(
                d,
                &self.baker.spots_layout,
                &[
                    spots.as_entire_binding(),
                    corners.as_entire_binding(),
                    wgpu::BindingResource::TextureView(&view),
                ],
            ),
            rounds: rounds.collect(),
            light: Lightmap {
                scene: model.scene.clone(),
                roof: model.roof,
                samples: 0,
                view,
                meshes: Arc::new(meshes),
            },
            texel: atlas.texel,
            ready: false,
        }
    }
}
