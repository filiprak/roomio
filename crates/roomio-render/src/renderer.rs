//! The real-time renderer: one shadow map for the sun, a lit pass with
//! multisampling, then tone mapping into a [`Frame`].

use crate::develop::Develop;
use crate::lamp::{gaps, lamps};
use crate::outline::{self, LineVertex};
use crate::outside;
use crate::{Camera, Frame, Gpu, Lightmap, Target};
use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use roomio_core::solid::{Mesh, Role};
use roomio_core::{Id, Lighting};
use roomio_io::{Draw, Kind, Picture, Scene};
use std::collections::HashMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW_SIZE: u32 = 4096;
const SAMPLES: u32 = 4;

const LIGHT_TARGET: [Option<wgpu::ColorTargetState>; 1] = [Some(wgpu::ColorTargetState {
    format: LIGHT,
    blend: None,
    write_mask: wgpu::ColorWrites::ALL,
})];
const GLASS_TARGET: [Option<wgpu::ColorTargetState>; 1] = [Some(wgpu::ColorTargetState {
    format: LIGHT,
    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
    write_mask: wgpu::ColorWrites::COLOR,
})];

/// What a picture should show besides the scene and camera.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    /// Ceilings are there and keep the sun out. Off for views from above.
    pub roof: bool,
    /// Sky and ground around the building instead of a plain backdrop.
    pub sky: bool,
    /// Plain backdrop, linear light.
    pub backdrop: [f32; 3],
    pub highlight: Vec<Id>,
    /// Brightness in photographic stops. Realistic light indoors needs those from
    /// [`Tracer::meter`](crate::Tracer::meter) on top.
    pub exposure: f32,
    pub look: Look,
    /// Width in pixels of lines along the edges of everything; 0 for none.
    pub outlines: f32,
    /// Use the light given to [`Renderer::set_light`], if there is any.
    pub lit: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            roof: false,
            sky: false,
            backdrop: [0.90, 0.92, 0.92],
            highlight: Vec::new(),
            exposure: 0.0,
            look: Look::default(),
            outlines: 0.0,
            lit: false,
        }
    }
}

/// How light becomes a picture, besides its brightness. See
/// [`roomio_core::Lighting`] for what the numbers mean.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub contrast: f32,
    pub highlights: f32,
    pub warmth: f32,
    pub saturation: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { contrast: 0.0, highlights: 0.0, warmth: 0.0, saturation: 1.0 }
    }
}

impl Options {
    /// Develops pictures the way a project wants it. Only under a roof: views
    /// from above are for working.
    pub fn developed(mut self, l: &Lighting) -> Self {
        if self.roof {
            self.exposure += l.exposure as f32;
            self.look = Look {
                contrast: l.contrast as f32,
                highlights: l.highlights as f32,
                warmth: l.warmth as f32,
                saturation: l.saturation as f32,
            };
        }
        self
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: Mat4,
    inverse: Mat4,
    shadow: Mat4,
    eye: Vec4,
    sun: Vec4,
    sun_color: Vec4,
    photo: Vec4,
    backdrop: Vec4,
    above: Vec4,
    below: Vec4,
    lines: Vec4,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    model: Mat4,
    normal: Mat4,
    color: Vec4,
    params: Vec4,
    emissive: Vec4,
}

/// Numbers per corner: position, normal, texture and lightmap coordinates.
pub(crate) const FLAT_VERTEX: usize = 10;

/// A mesh that is ready to be drawn.
#[derive(Clone)]
pub(crate) struct GpuFlat {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    pub count: u32,
}

struct GpuMesh {
    /// Keeps the address, which is the cache key, from being reused.
    _source: Arc<Mesh>,
    flat: GpuFlat,
    /// Made when first needed, as not everyone wants to see them.
    lines: Option<Lines>,
}

struct Lines {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

struct GpuPicture {
    _source: Option<Arc<Picture>>,
    bind: wgpu::BindGroup,
}

struct Targets {
    output: Target,
    light: wgpu::TextureView,
    depth: wgpu::TextureView,
    develop: wgpu::BindGroup,
}

pub struct Renderer {
    gpu: Gpu,
    solid: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    backdrop: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    develop: Develop,
    globals: wgpu::Buffer,
    scene_layout: wgpu::BindGroupLayout,
    light_layout: wgpu::BindGroupLayout,
    shadow_sampler: wgpu::Sampler,
    light_sampler: wgpu::Sampler,
    /// Without and with a roof.
    lights: [Option<Lightmap>; 2],
    /// For when there is no lightmap.
    no_light: wgpu::TextureView,
    no_outside: wgpu::TextureView,
    shadow_view: wgpu::TextureView,
    /// What the shadow map shows: from where, and which meshes in which places.
    shadowed: Option<(Mat4, Vec<(Arc<Mesh>, Mat4)>)>,
    sampler: wgpu::Sampler,
    meshes: HashMap<usize, GpuMesh>,
    pictures: HashMap<usize, GpuPicture>,
    targets: Option<Targets>,
}

/// Cache key of the plain white picture used by surfaces without one.
const WHITE: usize = 0;

impl Renderer {
    pub fn new() -> Result<Self> {
        Self::on(Gpu::new()?)
    }

    /// Uses a graphics device that is already open.
    pub fn on(gpu: Gpu) -> Result<Self> {
        let d = &gpu.device;
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("shader.wgsl"), include_str!("outside.wgsl")).into(),
            ),
        });

        let globals = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let storage = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let scene_layout = layout(
            "scene",
            &[
                entry(0, both, uniform),
                entry(1, both, storage),
                entry(2, fragment, storage),
                entry(3, fragment, storage),
            ],
        );
        let comparison = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison);
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let float = |filterable| texture(wgpu::TextureSampleType::Float { filterable });
        let light_layout = layout(
            "light",
            &[
                entry(0, fragment, texture(wgpu::TextureSampleType::Depth)),
                entry(1, fragment, comparison),
                entry(2, both, float(true)),
                entry(3, fragment, filtering),
                entry(4, fragment, float(true)),
                entry(5, fragment, filtering),
            ],
        );
        let picture_layout =
            layout("picture", &[entry(0, fragment, float(true)), entry(1, fragment, filtering)]);

        let pipeline_layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let lit =
            pipeline_layout(&[Some(&scene_layout), Some(&light_layout), Some(&picture_layout)]);
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2
        ];
        let vertices = [Some(wgpu::VertexBufferLayout {
            array_stride: FLAT_VERTEX as u64 * 4,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })];
        let line_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Snorm16x4, 3 => Snorm16x4
        ];
        let line_vertices = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<LineVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &line_attributes,
        })];
        let pass = |label: &str,
                    layout: &wgpu::PipelineLayout,
                    (vs, fs): (&str, Option<&str>),
                    buffers: &[Option<wgpu::VertexBufferLayout>],
                    cull: Option<wgpu::Face>,
                    depth: wgpu::DepthStencilState,
                    samples: u32| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState { cull_mode: cull, ..Default::default() },
                depth_stencil: Some(depth),
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: fs.map(|fs| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: if fs == "fs_glass" { &GLASS_TARGET } else { &LIGHT_TARGET },
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let depth = |write, compare, format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        };
        let back = Some(wgpu::Face::Back);
        use wgpu::CompareFunction::{Always, GreaterEqual, LessEqual};
        let solid = pass(
            "solid",
            &lit,
            ("vs_main", Some("fs_main")),
            &vertices,
            back,
            depth(true, GreaterEqual, DEPTH),
            SAMPLES,
        );
        let glass = pass(
            "glass",
            &lit,
            ("vs_main", Some("fs_glass")),
            &vertices,
            back,
            depth(false, GreaterEqual, DEPTH),
            SAMPLES,
        );
        let backdrop = pass(
            "backdrop",
            &lit,
            ("vs_screen", Some("fs_backdrop")),
            &[],
            None,
            depth(false, Always, DEPTH),
            SAMPLES,
        );
        let shadow = pass(
            "shadow",
            &pipeline_layout(&[Some(&scene_layout)]),
            ("vs_shadow", None),
            &vertices,
            None,
            depth(true, LessEqual, SHADOW),
            1,
        );
        let line = pass(
            "line",
            &lit,
            ("vs_line", Some("fs_line")),
            &line_vertices,
            None,
            depth(false, GreaterEqual, DEPTH),
            SAMPLES,
        );
        let shadow_view = texture_view(d, "shadow", SHADOW_SIZE, SHADOW_SIZE, SHADOW, 1);
        let shadow_sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(LessEqual),
            ..Default::default()
        });
        let light_sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let no_light = texture_view(d, "no light", 1, 1, LIGHT, 1);
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        Ok(Self {
            solid,
            glass,
            backdrop,
            shadow,
            line,
            develop: Develop::samples(d),
            globals,
            scene_layout,
            light_layout,
            shadow_sampler,
            light_sampler,
            lights: [None, None],
            no_light,
            no_outside: outside::plain(d, &gpu.queue),
            shadow_view,
            shadowed: None,
            sampler,
            meshes: HashMap::new(),
            pictures: HashMap::new(),
            targets: None,
            gpu,
        })
    }

    /// Keeps light to draw scenes with from now on. Replaces what there was for
    /// scenes with, or without, a roof.
    pub fn set_light(&mut self, light: Lightmap) {
        let roof = light.roof as usize;
        self.lights[roof] = Some(light);
    }

    /// The light for scenes with or without a roof.
    pub fn light(&self, roof: bool) -> Option<&Lightmap> {
        self.lights[roof as usize].as_ref()
    }

    pub fn device_name(&self) -> &str {
        &self.gpu.name
    }

    /// Takes a picture. Blocks until it is finished.
    pub fn render(&mut self, scene: &Scene, camera: &Camera, o: &Options) -> Result<Frame> {
        self.upload(scene, o.outlines > 0.0);
        self.resize(o.width, o.height);
        let targets = self.targets.as_ref().expect("made by resize");
        let (d, queue) = (&self.gpu.device, &self.gpu.queue);

        let is_ceiling = |x: &Draw| x.kind == Kind::Shell(Role::Ceiling);
        let visible: Vec<&Draw> = scene.draws.iter().filter(|x| o.roof || !is_ceiling(x)).collect();
        let light = self.light(o.roof).filter(|_| o.lit);
        let flats = light.map_or_else(|| vec![None; visible.len()], |l| l.meshes(&visible));
        let mut draws: Vec<(&Draw, Option<&GpuFlat>)> = visible.into_iter().zip(flats).collect();
        // Solid things first, then see-through ones from far to near.
        let far = |x: &Draw| {
            let p = x.mesh.positions.first().copied().unwrap_or_default();
            x.transform.transform_point3(p.into()).distance(camera.eye)
        };
        let clear = |x: &(&Draw, Option<&GpuFlat>)| x.0.surface.alpha < 1.0;
        draws.sort_by(|a, b| {
            clear(a).cmp(&clear(b)).then_with(|| {
                if clear(a) { far(b.0).total_cmp(&far(a.0)) } else { std::cmp::Ordering::Equal }
            })
        });
        let first_clear = draws.iter().position(clear).unwrap_or(draws.len()) as u32;
        let mut instances: Vec<Instance> = draws
            .iter()
            .map(|(x, _)| {
                let s = &x.surface;
                let selected = o.highlight.contains(&x.object);
                Instance {
                    model: x.transform,
                    normal: x.transform.inverse().transpose(),
                    color: Vec3::from(s.color).extend(s.alpha),
                    params: Vec4::new(
                        s.roughness,
                        s.metallic,
                        1.0 / s.tile.max(1e-4),
                        selected as u32 as f32,
                    ),
                    emissive: Vec3::from(s.emissive).extend(0.0),
                }
            })
            .collect();
        if instances.is_empty() {
            instances.push(Instance::zeroed()); // a buffer cannot be empty
        }
        let instances = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let lamps = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lamps"),
            contents: bytemuck::cast_slice(&lamps(scene)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let gaps = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gaps"),
            contents: bytemuck::cast_slice(&gaps(scene)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let scene_bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &self.scene_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: instances.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: lamps.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: gaps.as_entire_binding() },
            ],
        });

        let view_proj = camera.matrix(targets.output.width as f32 / targets.output.height as f32);
        let globals = Globals {
            lines: Vec4::new(
                targets.output.width as f32,
                targets.output.height as f32,
                o.outlines,
                light.is_some() as u32 as f32,
            ),
            ..globals(scene, camera, view_proj, o)
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        // While only the camera moves, the shadows stay as they are.
        let solid = draws[..first_clear as usize].iter().map(|(x, _)| (&x.mesh, x.transform));
        let same_shadows = self.shadowed.as_ref().is_some_and(|(from, things)| {
            let things = things.iter().map(|(mesh, place)| (Arc::as_ptr(mesh), *place));
            *from == globals.shadow && things.eq(solid.clone().map(|(m, t)| (Arc::as_ptr(m), t)))
        });
        let shadowed =
            (!same_shadows).then(|| (globals.shadow, solid.map(|(m, t)| (m.clone(), t)).collect()));

        // Reading the photo takes a moment; from above it cannot be seen.
        let outside = if o.sky { self.gpu.outside(scene)? } else { self.no_outside.clone() };
        let light_view = light.map_or(&self.no_light, |l| &l.view);
        let light_bind = crate::tracer::bind(
            d,
            &self.light_layout,
            &[
                wgpu::BindingResource::TextureView(&self.shadow_view),
                wgpu::BindingResource::Sampler(&self.shadow_sampler),
                wgpu::BindingResource::TextureView(light_view),
                wgpu::BindingResource::Sampler(&self.light_sampler),
                wgpu::BindingResource::TextureView(&outside),
                wgpu::BindingResource::Sampler(&self.sampler),
            ],
        );

        let mut encoder = d.create_command_encoder(&Default::default());
        let draw = |pass: &mut wgpu::RenderPass, range: std::ops::Range<u32>, pictures: bool| {
            for i in range {
                let (x, flat) = draws[i as usize];
                let plain = self.meshes.get(&address(&x.mesh)).map(|m| &m.flat);
                let Some(mesh) = flat.or(plain) else { continue };
                if pictures {
                    let key = x.surface.picture.as_ref().map_or(WHITE, address);
                    pass.set_bind_group(2, &self.pictures[&key].bind, &[]);
                }
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.count, 0, i..i + 1);
            }
        };
        if shadowed.is_some() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(depth_attachment(&self.shadow_view, 1.0)),
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow);
            pass.set_bind_group(0, &scene_bind, &[]);
            draw(&mut pass, 0..first_clear, false);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("light"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.light,
                    depth_slice: None,
                    // Mixed when it is developed.
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(depth_attachment(&targets.depth, 0.0)),
                ..Default::default()
            });
            pass.set_bind_group(0, &scene_bind, &[]);
            pass.set_bind_group(1, &light_bind, &[]);
            pass.set_bind_group(2, &self.pictures[&WHITE].bind, &[]);
            pass.set_pipeline(&self.backdrop);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.solid);
            draw(&mut pass, 0..first_clear, true);
            pass.set_pipeline(&self.glass);
            draw(&mut pass, first_clear..draws.len() as u32, true);
            if o.outlines > 0.0 {
                pass.set_pipeline(&self.line);
                for (i, (x, _)) in (0..).zip(&draws) {
                    let mesh = self.meshes.get(&address(&x.mesh));
                    let Some(lines) = mesh.and_then(|m| m.lines.as_ref()) else { continue };
                    pass.set_vertex_buffer(0, lines.vertices.slice(..));
                    pass.set_index_buffer(lines.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..lines.count, 0, i..i + 1);
                }
            }
        }
        let output = &targets.output.view;
        self.develop.run(queue, &mut encoder, &targets.develop, output, o);
        let frame = targets.output.finish(&self.gpu, encoder)?;
        if shadowed.is_some() {
            self.shadowed = shadowed;
        }
        Ok(frame)
    }

    /// Copies new meshes and pictures to the GPU and frees unused ones.
    fn upload(&mut self, scene: &Scene, outlines: bool) {
        let d = &self.gpu.device;
        let used: std::collections::HashSet<usize> = scene
            .draws
            .iter()
            .flat_map(|x| {
                [Some(address(&x.mesh)), x.surface.picture.as_ref().map(address)]
                    .into_iter()
                    .flatten()
            })
            .collect();
        self.meshes.retain(|k, _| used.contains(k));
        self.pictures.retain(|k, _| *k == WHITE || used.contains(k));
        for x in &scene.draws {
            let buffer = |contents: &[u8], usage| {
                d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh"),
                    contents,
                    usage,
                })
            };
            let mesh = self.meshes.entry(address(&x.mesh)).or_insert_with(|| {
                let m = &x.mesh;
                let vertices: Vec<[f32; FLAT_VERTEX]> = (0..m.positions.len())
                    .map(|i| {
                        let ([a, b, c], [d, e, f], [g, h]) =
                            (m.positions[i], m.normals[i], m.uvs[i]);
                        // Not in any lightmap
                        [a, b, c, d, e, f, g, h, -1.0, -1.0]
                    })
                    .collect();
                GpuMesh {
                    _source: m.clone(),
                    flat: GpuFlat {
                        vertices: buffer(
                            bytemuck::cast_slice(&vertices),
                            wgpu::BufferUsages::VERTEX,
                        ),
                        indices: buffer(
                            bytemuck::cast_slice(&m.indices),
                            wgpu::BufferUsages::INDEX,
                        ),
                        count: m.indices.len() as u32,
                    },
                    lines: None,
                }
            });
            if outlines && mesh.lines.is_none() {
                let vertices = outline::lines(&x.mesh);
                let indices: Vec<u32> = (0..vertices.len() as u32)
                    .step_by(4)
                    .flat_map(|i| [i, i + 1, i + 2, i + 2, i + 1, i + 3])
                    .collect();
                mesh.lines = Some(Lines {
                    vertices: buffer(bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX),
                    indices: buffer(bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX),
                    count: indices.len() as u32,
                });
            }
        }
        let pictures = scene.draws.iter().filter_map(|x| x.surface.picture.as_ref());
        for source in std::iter::once(None).chain(pictures.map(Some)) {
            let key = source.map_or(WHITE, address);
            if !self.pictures.contains_key(&key) {
                let bind = match source {
                    Some(p) => self.picture(p.width, p.height, &p.rgba),
                    None => self.picture(1, 1, &[255; 4]),
                };
                self.pictures.insert(key, GpuPicture { _source: source.cloned(), bind });
            }
        }
    }

    fn picture(&self, width: u32, height: u32, rgba: &[u8]) -> wgpu::BindGroup {
        let levels = mipmaps(width, height, rgba);
        let all: Vec<u8> = levels.concat();
        let texture = self.gpu.device.create_texture_with_data(
            &self.gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("picture"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: levels.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &all,
        );
        self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout: &self.solid.get_bind_group_layout(2),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, max), height.clamp(1, max));
        if self
            .targets
            .as_ref()
            .is_some_and(|t| (t.output.width, t.output.height) == (width, height))
        {
            return;
        }
        let d = &self.gpu.device;
        let light = texture_view(d, "light", width, height, LIGHT, SAMPLES);
        let develop = self.develop.bind(d, &[&light]);
        self.targets = Some(Targets {
            output: Target::new(&self.gpu, width, height),
            light,
            depth: texture_view(d, "depth", width, height, DEPTH, SAMPLES),
            develop,
        });
    }
}

fn address<T>(x: &Arc<T>) -> usize {
    Arc::as_ptr(x) as usize
}

fn texture_view(
    d: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::TextureView {
    d.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
    .create_view(&Default::default())
}

fn depth_attachment(
    view: &wgpu::TextureView,
    clear: f32,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(clear),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    }
}

/// Light outside, which depends on the height of the sun.
pub(crate) struct Daylight {
    /// How much light the sky gives, from 0 at night to 1.
    pub day: f32,
    pub sun_color: Vec3,
}

/// The lower the sun, the weaker and redder it gets; below the horizon the sky
/// only keeps a trace of light.
pub(crate) fn daylight(scene: &Scene) -> Daylight {
    let height = scene.sun_direction().y;
    let day = smoothstep(-0.12, 0.25, height);
    let warm = smoothstep(0.0, 0.5, height);
    Daylight {
        day,
        sun_color: Vec3::new(1.0, 0.72 + 0.22 * warm, 0.45 + 0.42 * warm)
            * 3.6
            * smoothstep(-0.02, 0.2, height)
            * scene.lighting.sunlight as f32,
    }
}

fn globals(scene: &Scene, camera: &Camera, view_proj: Mat4, o: &Options) -> Globals {
    let sun = scene.sun_direction();
    let (center, radius) = (scene.center(), scene.radius() * 1.05);
    let up = if sun.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
    let shadow = Mat4::orthographic_rh(-radius, radius, -radius, radius, 0.0, 4.0 * radius)
        * Mat4::look_at_rh(center + sun * 2.0 * radius, center, up);
    let Daylight { day, sun_color } = daylight(scene);
    // Indoors, light has bounced off walls and floor and lost the blue of the sky.
    let level = 0.04 + 0.96 * day;
    // At night there is always enough light to see what one is doing.
    let (above, below) = if scene.sun.is_low() {
        let glow = Vec3::new(0.34, 0.32, 0.31);
        (glow * 0.9 + 0.1 * level, glow + 0.1 * level)
    } else if o.roof {
        (Vec3::new(0.84, 0.82, 0.79) * level, Vec3::new(0.80, 0.76, 0.70) * level)
    } else {
        (Vec3::new(0.70, 0.73, 0.77) * level, Vec3::new(0.50, 0.48, 0.46) * level)
    };
    let sky = scene.lighting.skylight as f32;
    Globals {
        view_proj,
        inverse: view_proj.inverse(),
        shadow,
        eye: camera.eye.extend(1.0),
        sun: sun.extend(2.0 * radius / SHADOW_SIZE as f32),
        sun_color: sun_color.extend(outside::glare(scene)),
        photo: Vec4::X * outside::brightness(scene, day),
        backdrop: Vec3::from(o.backdrop).extend(o.sky as u32 as f32),
        above: (above * sky).extend(0.0),
        below: (below * sky).extend(0.0),
        lines: Vec4::ZERO,
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The picture at full size, half size, and so on down to one pixel.
fn mipmaps(width: u32, height: u32, rgba: &[u8]) -> Vec<Vec<u8>> {
    let mut levels = vec![rgba.to_vec()];
    let (mut w, mut h) = (width as usize, height as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let last = &levels[levels.len() - 1];
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| {
                        let (px, py) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        last[(py * w + px) * 4 + c] as u32
                    };
                    next.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
                }
            }
        }
        levels.push(next);
        (w, h) = (nw, nh);
    }
    levels
}
