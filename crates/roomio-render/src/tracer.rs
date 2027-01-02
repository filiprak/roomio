//! The realistic renderer: follows light through the scene and gets better the
//! longer it runs. Needs no ray tracing hardware. Faster once [`Tracer::bake`]
//! has lit the surfaces, as paths can end there.

use crate::baker::Baker;
use crate::bvh;
use crate::develop::Develop;
use crate::lamp::lamps;
use crate::meter::Meter;
use crate::outside;
use crate::renderer::{Daylight, Options, daylight};
use crate::{Camera, Frame, Gpu, Target, unwrap};
use anyhow::{Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Vec2, Vec3, Vec4};
use roomio_core::solid::Role;
use roomio_io::{Draw, Kind, Scene};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;

/// Work is handed to the GPU in pieces of about this length, so that the
/// desktop, which shares it, keeps running smoothly.
const PIECE: Duration = Duration::from_millis(12);
/// Width of the map of sunlight in pixels; the same as in `trace.wgsl`.
const SUN_MAP: u32 = 2048;
/// Rounds of smoothing, each reaching twice as far. Odd, so that the result
/// ends up where `finish` looks for it.
pub(crate) const ROUNDS: usize = 5;
pub(crate) const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    eye: Vec4,
    right: Vec4,
    up: Vec4,
    forward: Vec4,
    sun: Vec4,
    sun_color: Vec4,
    photo: Vec4,
    backdrop: Vec4,
    sun_map: Vec4,
    size: [u32; 4],
    counts: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Triangle {
    a: [f32; 3],
    material: u32,
    b: [f32; 3],
    kind: u32,
    c: [f32; 3],
    _pad: u32,
}

const SOLID: u32 = 0;
const CUTOUT: u32 = 1;
const CLEAR: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Look {
    normals: [u32; 3],
    uvs: [[f32; 2]; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Material {
    color: Vec4,
    emissive: Vec4,
    params: Vec4,
    picture: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Window {
    corner: Vec4,
    u: Vec4,
    v: Vec4,
    normal: Vec4,
}

/// A scene as the shader wants it.
struct Model {
    nodes: Vec<bvh::Node>,
    triangles: Vec<Triangle>,
    looks: Vec<Look>,
    materials: Vec<Material>,
    texels: Vec<u32>,
    windows: Vec<Window>,
    sorted: Vec<Vec<u32>>,
}

pub(crate) struct GpuModel {
    pub scene: Arc<Scene>,
    pub roof: bool,
    /// For each visible object, where the tree has its triangles.
    pub sorted: Vec<Vec<u32>>,
    /// Without selection, which changes more often than the rest.
    materials: Vec<Material>,
    material_buffer: wgpu::Buffer,
    pub bind: wgpu::BindGroup,
    windows: u32,
    pub triangles: usize,
}

struct Targets {
    output: Target,
    sums: wgpu::BindGroup,
    rounds: Vec<wgpu::BindGroup>,
    finish: wgpu::BindGroup,
    develop: wgpu::BindGroup,
}

pub struct Tracer {
    pub(crate) gpu: Gpu,
    trace: wgpu::ComputePipeline,
    map_sun: wgpu::ComputePipeline,
    prepare: wgpu::ComputePipeline,
    smooth: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    develop: Develop,
    meter: Meter,
    view: wgpu::Buffer,
    sampler: wgpu::Sampler,
    spacings: Vec<wgpu::Buffer>,
    pub(crate) baker: Baker,
    /// Stands in for the light on the surfaces until there is some.
    no_cache: wgpu::BindGroup,
    model_layout: wgpu::BindGroupLayout,
    pub(crate) sums_layout: wgpu::BindGroupLayout,
    pub(crate) round_layout: wgpu::BindGroupLayout,
    finish_layout: wgpu::BindGroupLayout,
    pub(crate) model: Option<GpuModel>,
    targets: Option<Targets>,
    /// What the samples so far are of.
    subject: Option<(Camera, Options)>,
    progress: Progress,
}

/// How many rows of a picture take about one [`PIECE`].
struct Rows(u32);

impl Default for Rows {
    fn default() -> Self {
        Self(64)
    }
}

/// Samples of a picture, added one by one and a few rows at a time.
#[derive(Default)]
pub(crate) struct Progress {
    /// Every pixel has this many.
    pub samples: u32,
    /// The rows that have the next one already.
    row: u32,
    rows: Rows,
}

impl Progress {
    /// Forgets the samples, but not how fast the work went.
    pub fn restart(&mut self) {
        (self.samples, self.row) = (0, 0);
    }
}

/// A scene and the picture to work on, without a camera.
fn plain_view(model: &GpuModel, texel: f32, size: [u32; 4]) -> View {
    let sun = model.scene.sun_direction();
    let Daylight { day, sun_color } = daylight(&model.scene);
    View {
        sun: sun.extend(0.0),
        sun_color: sun_color.extend(outside::glare(&model.scene)),
        photo: Vec4::new(outside::brightness(&model.scene, day), texel, 0.0, 0.0),
        sun_map: model.scene.center().extend(model.scene.radius() * 1.05),
        size,
        counts: [model.windows, model.scene.lamps.len() as u32, 0, 0],
        ..View::zeroed()
    }
}

impl Tracer {
    pub fn on(gpu: Gpu) -> Self {
        let d = &gpu.device;
        let source = |own: &str| [include_str!("view.wgsl"), own].concat();
        let shader = |label, own| {
            d.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source(own).into()),
            })
        };
        let light_shader = shader("light", include_str!("light.wgsl"));
        let trace = concat!(include_str!("trace.wgsl"), include_str!("outside.wgsl"));
        let trace_shader = {
            let checks = wgpu::ShaderRuntimeChecks {
                force_loop_bounding: false,
                ..wgpu::ShaderRuntimeChecks::checked()
            };
            let desc = wgpu::ShaderModuleDescriptor {
                label: Some("trace"),
                source: wgpu::ShaderSource::Wgsl(source(trace).into()),
            };
            // SAFETY: every loop in it ends: they count up to a limit, or walk a
            // tree that has no cycles. All other checks stay on.
            unsafe { d.create_shader_module_trusted(desc, checks) }
        };
        let denoise_shader = shader("denoise", include_str!("denoise.wgsl"));

        let layout = |label, types: &[wgpu::BindingType]| {
            let entries: Vec<_> = (0..)
                .zip(types)
                .map(|(binding, ty)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: *ty,
                    count: None,
                })
                .collect();
            d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let uniform = buffer(wgpu::BufferBindingType::Uniform);
        let read = buffer(wgpu::BufferBindingType::Storage { read_only: true });
        let write = buffer(wgpu::BufferBindingType::Storage { read_only: false });
        let picture = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: LIGHT,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let outside = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let model_layout = layout(
            "model",
            &[uniform, read, read, read, read, read, read, read, outside, filtering, write],
        );
        let sums_layout = layout("sums", &[write; 4]);
        let round_layout = layout("round", &[write, write, uniform, picture]);
        let finish_layout = layout("finish", &[write, write, uniform, picture, picture]);
        let pipeline = |module, entry, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (model, sums) = (Some(&model_layout), Some(&sums_layout));
        let all = [model, sums, Some(&round_layout)];
        let spots_layout = layout("spots", &[read, read, outside]);
        let no_cache = no_cache(d, &spots_layout);
        let baker = Baker::new(
            pipeline(&trace_shader, "bake", &[model, sums, Some(&spots_layout)]),
            ["prepare", "smooth_out", "finish"].map(|e| pipeline(&light_shader, e, &all)),
            spots_layout.clone(),
        );
        let view = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: size_of::<View>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let spacings = (0..=ROUNDS)
            .map(|i| {
                let spacing = [(1u32 << i) >> 1, 0, 0, 0];
                d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("spacing"),
                    contents: bytemuck::bytes_of(&spacing),
                    usage: wgpu::BufferUsages::UNIFORM,
                })
            })
            .collect();
        Self {
            trace: pipeline(&trace_shader, "main", &[model, sums, Some(&spots_layout)]),
            map_sun: pipeline(&trace_shader, "map_sun", &[model]),
            prepare: pipeline(&denoise_shader, "prepare", &all),
            smooth: pipeline(&denoise_shader, "smooth_out", &all),
            finish: pipeline(&denoise_shader, "finish", &[model, sums, Some(&finish_layout)]),
            develop: Develop::traced(d),
            meter: Meter::new(
                d,
                pipeline(&trace_shader, "meter", &[model, sums, Some(&spots_layout)]),
                &sums_layout,
            ),
            view,
            sampler,
            baker,
            no_cache,
            spacings,
            model_layout,
            sums_layout,
            round_layout,
            finish_layout,
            model: None,
            targets: None,
            subject: None,
            progress: Progress::default(),
            gpu,
        }
    }

    /// Adds samples until there are `enough` or `time` is up. Starts over when
    /// something changed since the last call, and else goes on where that
    /// stopped. Returns how many samples every pixel has.
    pub fn refine(
        &mut self,
        scene: &Arc<Scene>,
        camera: &Camera,
        o: &Options,
        enough: u32,
        time: Duration,
    ) -> Result<u32> {
        self.load(scene, o.roof)?;
        // However it is developed, it is the same light.
        let same = |(c, before): &(Camera, Options)| {
            c == camera
                && *before == Options { exposure: before.exposure, look: before.look, ..o.clone() }
        };
        let subject = (*camera, o.clone());
        if self.subject.as_ref().is_some_and(same) {
            self.subject = Some(subject);
        } else {
            self.resize(o.width, o.height)?;
            self.select(o);
            self.subject = Some(subject);
            self.progress.restart();
        }
        self.trace(enough, time)?;
        Ok(self.progress.samples)
    }

    /// Gets a scene ready. Forgets everything about the one before.
    pub(crate) fn load(&mut self, scene: &Arc<Scene>, roof: bool) -> Result<()> {
        let same = |m: &GpuModel| Arc::ptr_eq(&m.scene, scene) && m.roof == roof;
        if !self.model.as_ref().is_some_and(same) {
            (self.model, self.subject, self.baker.bake) = (None, None, None);
            let model = self.upload(scene, roof)?;
            let (size, all) = ([SUN_MAP; 2], Duration::MAX);
            self.run(&mut Progress::default(), size, 1, all, |pass, row, sample| {
                self.write_plain_view(&model, [SUN_MAP, SUN_MAP, row, sample]);
                pass.set_pipeline(&self.map_sun);
                pass.set_bind_group(0, &model.bind, &[]);
            })?;
            self.model = Some(model);
        }
        Ok(())
    }

    /// Photographic stops that suit eyes which got used to the light around a
    /// point in the last scene, wherever they look. Nothing if it has no roof, as
    /// daylight is what pictures are made for.
    pub fn meter(&self, eye: Vec3) -> Result<Option<f32>> {
        let Some(model) = self.model.as_ref().filter(|m| m.roof) else { return Ok(None) };
        let (cache, texel) = self.cache();
        let view = View {
            eye: eye.extend(1.0),
            ..plain_view(model, texel, [Meter::SIZE, Meter::SIZE, 0, 0])
        };
        self.gpu.queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
        let dimmed = outside::dimmed(&model.scene);
        self.meter.read(&self.gpu, &model.bind, cache, dimmed).map(Some)
    }

    /// Adds samples to every pixel of the view.
    fn trace(&mut self, enough: u32, time: Duration) -> Result<()> {
        let mut progress = std::mem::take(&mut self.progress);
        let targets = self.targets.as_ref().expect("made by refine");
        let model = self.model.as_ref().expect("made by refine");
        let size = [targets.output.width, targets.output.height];
        let done = self.run(&mut progress, size, enough, time, |pass, row, sample| {
            self.write_view(row, sample);
            pass.set_pipeline(&self.trace);
            pass.set_bind_group(0, &model.bind, &[]);
            pass.set_bind_group(1, &targets.sums, &[]);
            pass.set_bind_group(2, self.cache().0, &[]);
        });
        self.progress = progress;
        done
    }

    /// Runs a shader until a picture has `enough` samples or `time` is up.
    /// `prepare` gets the first row and the number of the sample.
    pub(crate) fn run(
        &self,
        p: &mut Progress,
        [width, height]: [u32; 2],
        enough: u32,
        time: Duration,
        prepare: impl Fn(&mut wgpu::ComputePass, u32, u32),
    ) -> Result<()> {
        let begin = Instant::now();
        while p.row > 0 || p.samples < enough {
            let now = p.rows.0.min(height - p.row);
            let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                prepare(&mut pass, p.row, p.samples);
                pass.dispatch_workgroups(width.div_ceil(8), now.div_ceil(8), 1);
            }
            let start = Instant::now();
            self.gpu.queue.submit([encoder.finish()]);
            self.gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            p.row += now;
            if now == p.rows.0 {
                let fit = PIECE.as_secs_f32() / start.elapsed().as_secs_f32().max(1e-5);
                let next = p.rows.0 as f32 * fit.clamp(0.5, 2.0);
                p.rows.0 = (next as u32).next_multiple_of(8).clamp(8, 8192);
            }
            if p.row >= height {
                p.samples += 1;
                p.row = 0;
            }
            if begin.elapsed() >= time {
                break;
            }
        }
        Ok(())
    }

    /// The light on the surfaces, where paths can end, and the size of a pixel
    /// of it in metres, which is 0 if there is none yet.
    fn cache(&self) -> (&wgpu::BindGroup, f32) {
        self.baker.bake.as_ref().map_or((&self.no_cache, 0.0), |b| b.cache())
    }

    /// Tells the shaders to work on the atlas of a scene.
    pub(crate) fn write_plain_view(&self, model: &GpuModel, size: [u32; 4]) {
        let view = plain_view(model, self.cache().1, size);
        self.gpu.queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
    }

    /// The picture as it is now, with the remaining noise smoothed out.
    pub fn picture(&mut self) -> Result<Frame> {
        if self.progress.row > 0 {
            // Some rows have more samples than others.
            self.trace(0, Duration::MAX)?;
        }
        let (Some(targets), Some(model), Some((_, o))) =
            (&self.targets, &self.model, &self.subject)
        else {
            anyhow::bail!("nothing was traced yet");
        };
        self.write_view(0, self.progress.samples.max(1));
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &model.bind, &[]);
            pass.set_bind_group(1, &targets.sums, &[]);
            let (x, y) = (targets.output.width.div_ceil(8), targets.output.height.div_ceil(8));
            let smooth = std::iter::repeat_n(&self.smooth, ROUNDS);
            let steps = std::iter::once(&self.prepare).chain(smooth);
            for (pipeline, round) in steps.zip(&targets.rounds) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(2, round, &[]);
                pass.dispatch_workgroups(x, y, 1);
            }
            pass.set_pipeline(&self.finish);
            pass.set_bind_group(2, &targets.finish, &[]);
            pass.dispatch_workgroups(x, y, 1);
        }
        let output = &targets.output.view;
        self.develop.run(&self.gpu.queue, &mut encoder, &targets.develop, output, o);
        targets.output.finish(&self.gpu, encoder)
    }

    fn write_view(&self, row: u32, sample: u32) {
        let (Some((camera, o)), Some(targets), Some(model)) =
            (&self.subject, &self.targets, &self.model)
        else {
            return;
        };
        let (width, height) = (targets.output.width, targets.output.height);
        let t = (camera.fov / 2.0).tan();
        let (right, forward) = (camera.right(), camera.forward());
        let view = View {
            eye: camera.eye.extend(1.0),
            right: (right * t * width as f32 / height as f32).extend(0.0),
            up: (right.cross(forward) * t).extend(0.0),
            forward: forward.extend(0.0),
            backdrop: Vec3::from(o.backdrop).extend(o.sky as u32 as f32),
            ..plain_view(model, self.cache().1, [width, height, row, sample])
        };
        self.gpu.queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
    }

    /// Marks the selected object.
    fn select(&self, o: &Options) {
        let Some(model) = &self.model else { return };
        let draws = visible(&model.scene, o.roof);
        let marked: Vec<Material> = draws
            .zip(&model.materials)
            .map(|(draw, m)| {
                let selected = o.highlight.contains(&draw.object);
                Material { emissive: m.emissive.with_w(selected as u32 as f32), ..*m }
            })
            .collect();
        let bytes = bytemuck::cast_slice(&marked);
        self.gpu.queue.write_buffer(&model.material_buffer, 0, bytes);
    }

    fn upload(&self, scene: &Arc<Scene>, roof: bool) -> Result<GpuModel> {
        let model = Model::new(scene, roof);
        let limit = self.gpu.device.limits().max_storage_buffer_binding_size;
        let buffer = |label, contents: &[u8], usage| {
            let fits = contents.len() as u64 <= limit;
            ensure!(fits, "this home has too much detail for a realistic picture on this computer");
            // A buffer cannot be empty.
            let contents = if contents.is_empty() { &[0; 256] } else { contents };
            Ok(self.gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: usage | wgpu::BufferUsages::STORAGE,
            }))
        };
        let none = wgpu::BufferUsages::empty();
        let material_buffer = buffer(
            "materials",
            bytemuck::cast_slice(&model.materials),
            wgpu::BufferUsages::COPY_DST,
        )?;
        let sun_map = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sun map"),
            size: (SUN_MAP * SUN_MAP) as u64 * 8,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let bind = bind(
            &self.gpu.device,
            &self.model_layout,
            &[
                self.view.as_entire_binding(),
                buffer("nodes", bytemuck::cast_slice(&model.nodes), none)?.as_entire_binding(),
                buffer("triangles", bytemuck::cast_slice(&model.triangles), none)?
                    .as_entire_binding(),
                buffer("looks", bytemuck::cast_slice(&model.looks), none)?.as_entire_binding(),
                material_buffer.as_entire_binding(),
                buffer("texels", bytemuck::cast_slice(&model.texels), none)?.as_entire_binding(),
                buffer("windows", bytemuck::cast_slice(&model.windows), none)?.as_entire_binding(),
                buffer("lamps", bytemuck::cast_slice(&lamps(scene)), none)?.as_entire_binding(),
                wgpu::BindingResource::TextureView(&self.gpu.outside(scene)?),
                wgpu::BindingResource::Sampler(&self.sampler),
                sun_map.as_entire_binding(),
            ],
        );
        Ok(GpuModel {
            scene: scene.clone(),
            roof,
            windows: model.windows.len() as u32,
            triangles: model.triangles.len(),
            sorted: model.sorted,
            materials: model.materials,
            material_buffer,
            bind,
        })
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let d = &self.gpu.device;
        let limits = d.limits();
        let max = limits.max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, max), height.clamp(1, max));
        let same = |t: &Targets| (t.output.width, t.output.height) == (width, height);
        if self.targets.as_ref().is_some_and(same) {
            return Ok(());
        }
        let size = width as u64 * height as u64 * 16;
        ensure!(
            size * 2 <= limits.max_storage_buffer_binding_size,
            "{width} × {height} is too large for a realistic picture on this computer"
        );
        let buffer = |label, size| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let texture = |label| {
            d.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: LIGHT,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
        };
        let (light, rest) = (texture("light"), texture("rest"));
        let sums = [("light sum", 1), ("color sum", 1), ("shape", 1), ("beside", 2)]
            .map(|(label, parts)| buffer(label, size * parts));
        let (a, b) = (buffer("smooth a", size), buffer("smooth b", size));
        // Round 0 only writes, to b; the others take turns.
        let rounds = self.spacings.iter().enumerate().map(|(i, spacing)| {
            let (before, after) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
            let resources = [
                before.as_entire_binding(),
                after.as_entire_binding(),
                spacing.as_entire_binding(),
                wgpu::BindingResource::TextureView(&light),
            ];
            bind(d, &self.round_layout, &resources)
        });
        // The last round wrote what this one reads.
        let finish = [
            a.as_entire_binding(),
            b.as_entire_binding(),
            self.spacings[0].as_entire_binding(),
            wgpu::BindingResource::TextureView(&light),
            wgpu::BindingResource::TextureView(&rest),
        ];
        self.targets = Some(Targets {
            output: Target::new(&self.gpu, width, height),
            sums: bind(d, &self.sums_layout, &sums.each_ref().map(|b| b.as_entire_binding())),
            rounds: rounds.collect(),
            finish: bind(d, &self.finish_layout, &finish),
            develop: self.develop.bind(d, &[&light, &rest]),
        });
        Ok(())
    }
}

/// As good as no light on the surfaces.
fn no_cache(d: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::BindGroup {
    let buffer = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("no spots"),
        size: 256,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let texture = d.create_texture(&wgpu::TextureDescriptor {
        label: Some("no lightmap"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: LIGHT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = wgpu::BindingResource::TextureView(&texture.create_view(&Default::default()));
    bind(d, layout, &[buffer.as_entire_binding(), buffer.as_entire_binding(), view])
}

pub(crate) fn bind(
    d: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource],
) -> wgpu::BindGroup {
    let entries: Vec<_> = (0..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource: resource.clone() })
        .collect();
    d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
}

pub(crate) fn visible(scene: &Scene, roof: bool) -> impl Iterator<Item = &Draw> {
    scene.draws.iter().filter(move |x| roof || x.kind != Kind::Shell(Role::Ceiling))
}

impl Model {
    fn new(scene: &Scene, roof: bool) -> Self {
        let mut materials = Vec::new();
        let mut texels: Vec<u32> = Vec::new();
        let mut windows = Vec::new();
        // Where each picture starts, and whether it has holes.
        let mut pictures: HashMap<*const roomio_io::Picture, (u32, bool)> = HashMap::new();
        let (mut corners, mut triangles, mut looks) = (Vec::new(), Vec::new(), Vec::new());
        let mut sorted = Vec::new();
        for draw in visible(scene, roof) {
            let s = &draw.surface;
            let mut picture = [0; 4];
            let mut holes = false;
            if let Some(p) = &s.picture {
                let (start, has_holes) = *pictures.entry(Arc::as_ptr(p)).or_insert_with(|| {
                    let start = texels.len() as u32;
                    let all = p.rgba.as_chunks::<4>().0;
                    texels.extend(all.iter().map(|c| u32::from_le_bytes(*c)));
                    (start, all.iter().any(|c| c[3] < 102))
                });
                (picture, holes) = ([start, p.width, p.height, 0], has_holes);
            }
            let kind = match holes {
                _ if s.alpha < 1.0 => CLEAR,
                true => CUTOUT,
                false => SOLID,
            };
            let is_lamp = draw.lamp as u32 as f32;
            let material = materials.len() as u32;
            materials.push(Material {
                color: Vec3::from(s.color).extend(s.alpha),
                emissive: Vec3::from(s.emissive).extend(0.0),
                params: Vec4::new(s.roughness, s.metallic, 1.0 / s.tile.max(1e-4), is_lamp),
                picture,
            });
            let mesh = &draw.mesh;
            let turn = Mat3::from_mat4(draw.transform.inverse().transpose());
            let first = corners.len();
            let mut numbers = Vec::with_capacity(mesh.indices.len() / 3);
            for t in mesh.indices.as_chunks::<3>().0 {
                let t = t.map(|i| i as usize);
                let [a, b, c] =
                    t.map(|i| draw.transform.transform_point3(mesh.positions[i].into()));
                if (b - a).cross(c - a).length_squared() < 1e-18 {
                    numbers.push(unwrap::NONE); // too thin to be hit
                    continue;
                }
                numbers.push(corners.len() as u32);
                corners.push([a, b, c]);
                triangles.push(Triangle {
                    a: a.into(),
                    material,
                    b: (b - a).into(),
                    kind,
                    c: (c - a).into(),
                    _pad: 0,
                });
                looks.push(Look {
                    normals: t.map(|i| pack_normal(turn * Vec3::from(mesh.normals[i]))),
                    uvs: t.map(|i| mesh.uvs[i]),
                });
            }
            sorted.push(numbers);
            // From above, light comes in everywhere.
            if roof && draw.kind == Kind::Shell(Role::Glass) {
                windows.extend(pane(&corners[first..]));
            }
        }
        let (nodes, order) = bvh::build(&corners);
        let mut place = vec![0; order.len()];
        (0..).zip(&order).for_each(|(new, old)| place[*old as usize] = new);
        for number in sorted.iter_mut().flatten().filter(|n| **n != unwrap::NONE) {
            *number = place[*number as usize];
        }
        Self {
            nodes,
            triangles: order.iter().map(|i| triangles[*i as usize]).collect(),
            looks: order.iter().map(|i| looks[*i as usize]).collect(),
            materials,
            texels,
            windows,
            sorted,
        }
    }
}

/// The largest side of a box.
fn pane(triangles: &[[Vec3; 3]]) -> Option<Window> {
    let area = |t: &&[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length();
    let t = triangles.iter().max_by(|a, b| area(a).total_cmp(&area(b)))?;
    // The right angle is opposite the longest side.
    let i = (0..3).max_by(|i, j| {
        let side = |i: &usize| t[(i + 1) % 3].distance(t[(i + 2) % 3]);
        side(i).total_cmp(&side(j))
    })?;
    let (corner, u, v) = (t[i], t[(i + 1) % 3] - t[i], t[(i + 2) % 3] - t[i]);
    let normal = u.cross(v);
    Some(Window {
        corner: corner.extend(0.0),
        u: u.extend(0.0),
        v: v.extend(0.0),
        normal: normal.normalize_or_zero().extend(normal.length()),
    })
}

/// Two 16 bit numbers: the direction on an unfolded octahedron.
fn pack_normal(n: Vec3) -> u32 {
    let n = n / (n.x.abs() + n.y.abs() + n.z.abs()).max(1e-20);
    let mut p = Vec2::new(n.x, n.y);
    if n.z < 0.0 {
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        p = Vec2::new((1.0 - n.y.abs()) * sign(n.x), (1.0 - n.x.abs()) * sign(n.y));
    }
    let pack = |v: f32| (v * 32767.0).round() as i16 as u16 as u32;
    pack(p.x) | pack(p.y) << 16
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomio_core::{Command, Project, Time};
    use roomio_io::Library;

    /// Brightness of each third of a picture from left to right.
    fn thirds(frame: &Frame) -> [f32; 3] {
        let mut sums = [0.0; 3];
        for (i, p) in frame.bgra.as_chunks::<4>().0.iter().enumerate() {
            let x = i as u32 % frame.width;
            sums[(x * 3 / frame.width) as usize] += p[1] as f32;
        }
        sums.map(|s| s * 3.0 / (frame.width * frame.height) as f32)
    }

    fn apartment(time: Time) -> (Arc<Scene>, Camera, Options) {
        let mut project = Project::new("Test");
        let commands = include_str!("../../../examples/apartment.json");
        project.apply(&serde_json::from_str::<Vec<Command>>(commands).unwrap()).unwrap();
        let altitude = Some(time.altitude());
        project.apply(&[Command::SetSun { azimuth: None, altitude }]).unwrap();
        let scene = Arc::new(Scene::build(&project, None, &mut Library::default(), &|_| None));
        let camera = Camera::new(Vec3::new(5.5, 1.6, 4.0), Vec3::new(1.0, 1.0, 0.5), 1.0);
        let o = Options { width: 96, height: 64, roof: true, sky: true, ..Default::default() };
        (scene, camera, o)
    }

    #[test]
    fn baked_light_looks_like_followed_light() {
        compare(Time::Day);
    }

    #[test]
    fn baked_light_looks_like_followed_light_at_night() {
        compare(Time::Night);
    }

    fn compare(time: Time) {
        let (scene, camera, o) = apartment(time);
        let gpu = Gpu::new().unwrap();
        let mut tracer = Tracer::on(gpu.clone());
        tracer.refine(&scene, &camera, &o, 400, Duration::from_secs(10)).unwrap();
        let o = Options { exposure: tracer.meter(camera.eye).unwrap().unwrap(), ..o };
        tracer.refine(&scene, &camera, &o, 0, Duration::ZERO).unwrap();
        let followed = thirds(&tracer.picture().unwrap());
        tracer.bake(&scene, true, 24, Duration::from_secs(20)).unwrap();
        let mut renderer = crate::Renderer::on(gpu).unwrap();
        renderer.set_light(tracer.lightmap().unwrap().unwrap());
        let frame = renderer.render(&scene, &camera, &Options { lit: true, ..o }).unwrap();
        let baked = thirds(&frame);
        for (a, b) in followed.iter().zip(baked) {
            assert!((a - b).abs() < 12.0, "{followed:?} {baked:?}");
        }
    }

    /// Paths that end at surfaces whose light is known find the same light as
    /// those that go on.
    #[test]
    fn known_light_does_not_change_the_picture() {
        let gpu = Gpu::new().unwrap();
        for time in [Time::Day, Time::Night] {
            let (scene, camera, o) = apartment(time);
            let mut tracer = Tracer::on(gpu.clone());
            let mut look = || {
                tracer.refine(&scene, &camera, &o, 400, Duration::from_secs(10)).unwrap();
                let picture = thirds(&tracer.picture().unwrap());
                tracer.progress.restart();
                tracer.bake(&scene, true, 32, Duration::MAX).unwrap();
                tracer.lightmap().unwrap();
                assert!(tracer.cache().1 > 0.0);
                picture
            };
            let (followed, known) = (look(), look());
            for (a, b) in followed.iter().zip(known) {
                assert!((a - b).abs() < 3.0, "{followed:?} {known:?}");
            }
        }
    }

    /// Eyes get used to a room, not to what they look at, and know how bright it
    /// is before all its light was followed.
    #[test]
    fn the_exposure_depends_on_the_place() {
        let (scene, camera, _) = apartment(Time::Day);
        let mut tracer = Tracer::on(Gpu::new().unwrap());
        assert_eq!(tracer.meter(camera.eye).unwrap(), None);
        tracer.bake(&scene, true, 2, Duration::MAX).unwrap();
        let early = tracer.meter(camera.eye).unwrap().unwrap();
        tracer.bake(&scene, true, 32, Duration::MAX).unwrap();
        tracer.lightmap().unwrap();
        let late = tracer.meter(camera.eye).unwrap().unwrap();
        assert!((early - late).abs() < 0.25, "{early} {late}");
        // A step to the side is hardly noticed.
        let near = tracer.meter(camera.eye + Vec3::X * 0.05).unwrap().unwrap();
        assert!((near - late).abs() < 0.1, "{near} {late}");
        // The bathroom has one small window, the living room three large ones.
        let living = tracer.meter(Vec3::new(3.0, 1.6, 2.2)).unwrap().unwrap();
        let bathroom = tracer.meter(Vec3::new(5.5, 1.6, 6.3)).unwrap().unwrap();
        assert!(bathroom > living + 0.25, "{bathroom} {living}");
    }

    /// Aiming at windows only makes the picture less noisy, not brighter or
    /// darker than waiting for light to find its way out.
    #[test]
    fn aiming_at_windows_does_not_change_the_light() {
        let (scene, camera, o) = apartment(Time::Day);
        let mut tracer = Tracer::on(Gpu::new().unwrap());
        let mut look = |aim: bool| {
            tracer.refine(&scene, &camera, &o, 0, Duration::ZERO).unwrap();
            tracer.progress.restart();
            if !aim {
                tracer.model.as_mut().unwrap().windows = 0;
            }
            tracer.refine(&scene, &camera, &o, 3000, Duration::from_secs(20)).unwrap();
            thirds(&tracer.picture().unwrap())
        };
        let (aimed, patient) = (look(true), look(false));
        for (a, b) in aimed.iter().zip(patient) {
            assert!((a - b).abs() < 4.0, "{aimed:?} {patient:?}");
        }
    }

    /// How far off the worst hundredth of the pixels is on average from a picture
    /// that is four times as large. Those are at edges.
    fn roughness(small: &Frame, large: &Frame) -> f32 {
        let linear = |v: u8| (v as f32 / 255.0).powf(2.2);
        let mut off: Vec<f32> = (0..small.width * small.height)
            .map(|i| {
                let (x, y) = (i % small.width * 4, i / small.width * 4);
                let parts = (0..16).map(|j| {
                    let at = (y + j / 4) * large.width + x + j % 4;
                    linear(large.bgra[at as usize * 4 + 1])
                });
                let mean = (parts.sum::<f32>() / 16.0).powf(1.0 / 2.2) * 255.0;
                (mean - small.bgra[i as usize * 4 + 1] as f32).abs()
            })
            .collect();
        off.sort_by(|a, b| b.total_cmp(a));
        let worst = off.len() / 100;
        off[..worst].iter().sum::<f32>() / worst as f32
    }

    #[test]
    fn edges_are_smooth() {
        let (scene, camera, o) = apartment(Time::Day);
        let o = Options { width: 240, height: 160, exposure: 2.0, ..o };
        let large = Options { width: 960, height: 640, ..o.clone() };
        let gpu = Gpu::new().unwrap();
        let mut renderer = crate::Renderer::on(gpu.clone()).unwrap();
        let mut quick = |o| renderer.render(&scene, &camera, o).unwrap();
        let quick = roughness(&quick(&o), &quick(&large));
        let mut tracer = Tracer::on(gpu);
        let mut exact = |o| {
            tracer.refine(&scene, &camera, o, 96, Duration::MAX).unwrap();
            tracer.picture().unwrap()
        };
        let exact = roughness(&exact(&o), &exact(&large));
        // Mixing light before developing it makes them about 35 and 41.
        assert!(quick < 20.0 && exact < 31.0, "{quick} {exact}");
    }

    #[test]
    fn stopping_halfway_does_not_change_the_picture() {
        let (scene, camera, o) = apartment(Time::Day);
        let mut tracer = Tracer::on(Gpu::new().unwrap());
        tracer.refine(&scene, &camera, &o, 8, Duration::MAX).unwrap();
        let whole = tracer.picture().unwrap();
        tracer.progress.restart();
        tracer.progress.rows = Rows(8);
        // Each call does a few rows, and the picture has to end the last sample.
        while tracer.refine(&scene, &camera, &o, 8, Duration::ZERO).unwrap() < 7 {}
        tracer.refine(&scene, &camera, &o, 8, Duration::ZERO).unwrap();
        let pieces = tracer.picture().unwrap();
        assert_eq!(tracer.progress.samples, 8);
        assert!(whole.bgra.iter().zip(&pieces.bgra).all(|(a, b)| a.abs_diff(*b) <= 1));
    }

    #[test]
    fn shadows_follow_the_scene() {
        let (day, camera, o) = apartment(Time::Day);
        let (evening, ..) = apartment(Time::Evening);
        let gpu = Gpu::new().unwrap();
        let mut used = crate::Renderer::on(gpu.clone()).unwrap();
        used.render(&day, &camera, &o).unwrap();
        let after = used.render(&evening, &camera, &o).unwrap();
        let fresh = crate::Renderer::on(gpu).unwrap().render(&evening, &camera, &o).unwrap();
        assert!(after.bgra == fresh.bgra);
    }
}
