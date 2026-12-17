//! Reusable `wgpu` pipeline for `holo.wgsl` — drives both the live Rune
//! pill overlay compositor and offscreen headless PNG renders.

use rune::wgpu;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HoloUniforms {
    /// `[viewport_w, viewport_h, pill_w, pill_h]` (logical px).
    pub size: [f32; 4],
    /// `[center_x, center_y, corner_radius, scale]`.
    pub geom: [f32; 4],
    /// `[clock, response, finish, emphasis]`. Flat (0) and foil (1) use
    /// radians and voice level; Soft flow (2) uses time and illumination.
    pub anim: [f32; 4],
    /// Continuous weights for working, approval, pearl and error. The
    /// remaining weight is listening, including while changing modes.
    pub weights: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<HoloUniforms>() == 64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoloMode {
    Listening,
    Working,
    Approval,
    Done,
    Error,
}

impl HoloMode {
    pub(crate) const fn weights(self) -> [f32; 4] {
        match self {
            Self::Listening => [0.0; 4],
            Self::Working => [1.0, 0.0, 0.0, 0.0],
            Self::Approval => [0.0, 1.0, 0.0, 0.0],
            Self::Done => [0.0, 0.0, 1.0, 0.0],
            Self::Error => [0.0, 0.0, 0.0, 1.0],
        }
    }
}

pub struct HoloPainter {
    pub format: wgpu::TextureFormat,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl HoloPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("haste-holo-pill"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("foil.wgsl"),
                    "\n",
                    include_str!("soft_flow.wgsl"),
                    "\n",
                    include_str!("holo.wgsl"),
                )
                .into(),
            ),
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("haste-holo-uniforms"),
            size: std::mem::size_of::<HoloUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("haste-holo-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("haste-holo-bind"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("haste-holo-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("haste-holo-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("holo_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("holo_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            format,
            uniform_buf,
            bind_group,
            pipeline,
        }
    }

    pub fn write_uniforms(&self, queue: &wgpu::Queue, uniforms: &HoloUniforms) {
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (uniforms as *const HoloUniforms).cast::<u8>(),
                std::mem::size_of::<HoloUniforms>(),
            )
        };
        queue.write_buffer(&self.uniform_buf, 0, bytes);
    }

    /// Draw inside an existing Rune `RenderPass` (called from `Renderer::draw_with`
    /// at our `El::effect` slot).
    pub fn draw_in_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..4, 0..1);
    }

    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        uniforms: &HoloUniforms,
        clear: bool,
    ) {
        self.write_uniforms(queue, uniforms);
        let load = if clear {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("haste-holo-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.draw_in_pass(&mut pass);
    }
}
