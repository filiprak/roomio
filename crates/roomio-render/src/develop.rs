//! Turns measured light into a picture, for both renderers.

use crate::{OUTPUT_FORMAT, Options};
use glam::Vec4;

pub(crate) struct Develop {
    pipeline: wgpu::RenderPipeline,
    settings: wgpu::Buffer,
}

impl Develop {
    /// For the samples of the renderer.
    pub fn samples(d: &wgpu::Device) -> Self {
        Self::new(d, include_str!("develop_samples.wgsl"), &[(0, true)])
    }

    /// For the surface in the middle of each pixel, and what else is in it.
    pub fn traced(d: &wgpu::Device) -> Self {
        Self::new(d, include_str!("develop_traced.wgsl"), &[(0, false), (2, false)])
    }

    /// Takes the bindings of the textures, and whether they have many samples.
    fn new(d: &wgpu::Device, parts: &str, textures: &[(u32, bool)]) -> Self {
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("develop"),
            source: wgpu::ShaderSource::Wgsl([include_str!("develop.wgsl"), parts].concat().into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let settings = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let mut entries = vec![entry(1, settings)];
        entries.extend(textures.iter().map(|(binding, multisampled)| {
            let texture = wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: *multisampled,
            };
            entry(*binding, texture)
        }));
        let layout = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("develop"),
            entries: &entries,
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
            size: size_of::<[Vec4; 2]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, settings }
    }

    /// Takes the textures in the order of their bindings.
    pub fn bind(&self, d: &wgpu::Device, textures: &[&wgpu::TextureView]) -> wgpu::BindGroup {
        let mut entries =
            vec![wgpu::BindGroupEntry { binding: 1, resource: self.settings.as_entire_binding() }];
        entries.extend([0, 2].into_iter().zip(textures).map(|(binding, view)| {
            wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
        }));
        d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("develop"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    pub fn run(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        bind: &wgpu::BindGroup,
        output: &wgpu::TextureView,
        o: &Options,
    ) {
        let look = &o.look;
        let settings = [
            Vec4::new(o.exposure.exp2(), look.contrast, look.warmth, look.saturation),
            Vec4::X * look.highlights,
        ];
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
