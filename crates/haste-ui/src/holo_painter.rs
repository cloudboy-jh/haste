//! Reusable `wgpu` pipeline for `holo.wgsl` — drives both the live Rune
//! pill overlay compositor and offscreen headless PNG renders.

use rune::wgpu;
use std::sync::{Arc, OnceLock};

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HoloUniforms {
    /// `[viewport_w, viewport_h, pill_w, pill_h]` (logical px).
    pub size: [f32; 4],
    /// `[center_x, center_y, corner_radius, scale]`.
    pub geom: [f32; 4],
    /// `[phase, voice, finish, emphasis]`. Flat (0), foil (1), matrix (2),
    /// or reduced-motion matrix (3).
    pub anim: [f32; 4],
    /// Continuous weights for working, approval, pearl and error. The
    /// remaining weight is listening, including while changing modes.
    pub weights: [f32; 4],
    /// Center relative to the shell, dot pitch, reveal.
    pub matrix: [f32; 4],
    /// 27 columns and the command tint, packed into seven vec4s.
    pub bands: [f32; 28],
    /// Panel center relative to the capsule, width and height (points).
    pub panel: [f32; 4],
    /// Expansion, direction, corner radius and attachment width.
    pub join: [f32; 4],
    /// Linear idle weight (negative disables Mercury), hover, pointer x, expansion direction.
    pub mercury: [f32; 4],
    /// Atlas tiles and interpolation weight.
    pub hare: [f32; 4],
    /// Rune slot center relative to the shell and extent outside Mercury.
    pub slot: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<HoloUniforms>() == 272);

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
    device: wgpu::Device,
    uniform_buf: wgpu::Buffer,
    bind_group: OnceLock<wgpu::BindGroup>,
    atlas: Arc<OnceLock<wgpu::TextureView>>,
    pipeline: wgpu::RenderPipeline,
}

impl HoloPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::pipeline(device, format, Arc::default())
    }

    pub(crate) fn for_layer(&self, format: wgpu::TextureFormat) -> Self {
        Self::pipeline(&self.device, format, self.atlas.clone())
    }

    fn pipeline(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        atlas: Arc<OnceLock<wgpu::TextureView>>,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("haste-holo-pill"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("foil.wgsl"), "\n", include_str!("holo.wgsl"),).into(),
            ),
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("haste-holo-uniforms"),
            size: std::mem::size_of::<HoloUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("haste-holo-pipeline"),
            layout: None,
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
            device: device.clone(),
            uniform_buf,
            bind_group: OnceLock::new(),
            atlas,
            pipeline,
        }
    }

    // The queue first becomes available when writing the frame uniforms.
    // Layer fades share this upload with the surface, including during speech.
    fn upload(&self, queue: &wgpu::Queue) -> wgpu::TextureView {
        use wgpu::util::DeviceExt;

        let mut hare = rune::image::png_rgba8(include_bytes!(
            "../../../ios/Haste/Assets.xcassets/HareMotion.imageset/motion.png"
        ))
        .expect("valid embedded hare atlas");
        assert_eq!((hare.width(), hare.height()), (1536, 1536));
        // Premultiply before bilinear filtering to avoid dark fringes on fur.
        for pixel in hare.pixels_mut() {
            let alpha = u16::from(pixel.0[3]);
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        let texture = self.device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("haste-pill-hare"),
                size: wgpu::Extent3d {
                    width: hare.width(),
                    height: hare.height(),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            hare.as_raw(),
        );
        texture.create_view(&Default::default())
    }

    fn bind(&self, queue: &wgpu::Queue) -> wgpu::BindGroup {
        let view = self.atlas.get_or_init(|| self.upload(queue));
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("haste-holo-bind"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        })
    }

    pub fn write_uniforms(&self, queue: &wgpu::Queue, uniforms: &HoloUniforms) {
        self.bind_group.get_or_init(|| self.bind(queue));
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
        let bind_group = self
            .bind_group
            .get()
            .expect("write uniforms before drawing");
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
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
