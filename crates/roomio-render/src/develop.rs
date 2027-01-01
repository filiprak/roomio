//! Turns measured light into a picture, for both renderers.

use crate::OUTPUT_FORMAT;
use glam::Vec4;

pub(crate) struct Develop {
    pipeline: wgpu::RenderPipeline,
    settings: wgpu::Buffer,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Exposure {
    /// Photographic stops.
    pub stops: f32,
    /// Adapt to how bright the picture is, like an eye.
    pub adapt: bool,
    /// The fourth channel says how much a pixel glows because it is selected.
    pub glow: bool,
}

impl Develop {
    pub fn new(d: &wgpu::Device) -> Self {
        let shader = d.create_shader_module(wgpu::include_wgsl!("develop.wgsl"));
        let visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("develop"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("develop"),
            layout: Some(&d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            })),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(OUTPUT_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let settings = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("exposure"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, settings }
    }

    pub fn bind(&self, d: &wgpu::Device, light: &wgpu::TextureView) -> wgpu::BindGroup {
        d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("develop"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(light),
                },
                wgpu::BindGroupEntry { binding: 1, resource: self.settings.as_entire_binding() },
            ],
        })
    }

    pub fn run(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        bind: &wgpu::BindGroup,
        output: &wgpu::TextureView,
        e: Exposure,
    ) {
        let flag = |on: bool| on as u32 as f32;
        let settings = Vec4::new(2f32.powf(e.stops), flag(e.adapt), flag(e.glow), 0.0);
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("develop"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
    }
}
