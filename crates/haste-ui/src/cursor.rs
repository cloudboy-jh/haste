//! Click-through agent cursor overlay: glides along a 130 ms eased Bezier arc
//! to where Haste acts, leaving a fading iridescent ribbon trail and subtle
//! arrival ripple. Never blocks clicks or steals focus.

use rune::compose::{Compositor, Frame};
use rune::wgpu;
use rune::{el, Cx, El, OverlayHandle, OverlayOptions, OverlaySpec, ScreenEdge};
use std::time::{Duration, Instant};

pub const CURSOR_GLIDE_DURATION: Duration = Duration::from_millis(130);
pub const CURSOR_FADE_DELAY: Duration = Duration::from_millis(900);

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CursorUniforms {
    pub meta: [f32; 4],
    pub arc0: [f32; 4],
    pub arc1: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<CursorUniforms>() == 48);

pub struct CursorPainter {
    pub format: wgpu::TextureFormat,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl CursorPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("haste-agent-cursor"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cursor.wgsl").into()),
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("haste-cursor-uniforms"),
            size: std::mem::size_of::<CursorUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("haste-cursor-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("haste-cursor-bind"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("haste-cursor-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("haste-cursor-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("cursor_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("cursor_fragment"),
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

    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        uniforms: &CursorUniforms,
    ) {
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (uniforms as *const CursorUniforms).cast::<u8>(),
                std::mem::size_of::<CursorUniforms>(),
            )
        };
        queue.write_buffer(&self.uniform_buf, 0, bytes);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("haste-cursor-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub struct CursorOverlayState {
    pub from: (f32, f32),
    pub ctrl: (f32, f32),
    pub to: (f32, f32),
    pub started_at: Instant,
    pub phase: f32,
    pub visible: bool,
    pub handle: Option<OverlayHandle<CursorOverlayState>>,
}

impl Default for CursorOverlayState {
    fn default() -> Self {
        Self {
            from: (400.0, 300.0),
            ctrl: (500.0, 220.0),
            to: (600.0, 300.0),
            started_at: Instant::now(),
            phase: 0.0,
            visible: false,
            handle: None,
        }
    }
}

impl CursorOverlayState {
    pub fn glide_to(&mut self, x: f32, y: f32) {
        let cur = self.current_pos();
        self.from = cur;
        self.to = (x, y);
        // Gentle upward arc control point scaled by travel distance.
        let dx = x - cur.0;
        let dy = y - cur.1;
        let dist = (dx * dx + dy * dy).sqrt().min(480.0);
        self.ctrl = ((cur.0 + x) * 0.5, (cur.1 + y) * 0.5 - dist * 0.22);
        self.started_at = Instant::now();
        self.visible = true;
    }

    pub fn current_pos(&self) -> (f32, f32) {
        let t = ease_out_cubic(
            (self.started_at.elapsed().as_secs_f32() / CURSOR_GLIDE_DURATION.as_secs_f32())
                .clamp(0.0, 1.0),
        );
        let inv = 1.0 - t;
        let x = inv * inv * self.from.0 + 2.0 * inv * t * self.ctrl.0 + t * t * self.to.0;
        let y = inv * inv * self.from.1 + 2.0 * inv * t * self.ctrl.1 + t * t * self.to.1;
        (x, y)
    }

    pub fn uniforms(&self, viewport: (f32, f32)) -> CursorUniforms {
        let elapsed = self.started_at.elapsed().as_secs_f32();
        let glide_s = CURSOR_GLIDE_DURATION.as_secs_f32();
        let progress = ease_out_cubic((elapsed / glide_s).clamp(0.0, 1.0));
        let ripple = if elapsed >= glide_s {
            ((elapsed - glide_s) / 0.35).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fade_after = glide_s + CURSOR_FADE_DELAY.as_secs_f32();
        let opacity = if !self.visible {
            0.0
        } else if elapsed > fade_after {
            (1.0 - (elapsed - fade_after) / 0.30).clamp(0.0, 1.0)
        } else {
            1.0
        };
        CursorUniforms {
            meta: [viewport.0, viewport.1, self.phase, opacity],
            arc0: [self.from.0, self.from.1, self.ctrl.0, self.ctrl.1],
            arc1: [self.to.0, self.to.1, progress, ripple],
        }
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

fn cursor_view(_s: &CursorOverlayState, _cx: &mut Cx<CursorOverlayState>) -> El {
    el().w_full().h_full()
}

pub struct CursorCompositor {
    painter: Option<(rune::compose::DeviceKey, CursorPainter)>,
}

impl CursorCompositor {
    pub fn new() -> Self {
        Self { painter: None }
    }
}

impl Default for CursorCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compositor<CursorOverlayState> for CursorCompositor {
    fn render(&mut self, f: &mut Frame<'_, CursorOverlayState>) {
        let key = f.device_key();
        let format = f.format;
        let rebuild = self
            .painter
            .as_ref()
            .map(|(k, p)| *k != key || p.format != format)
            .unwrap_or(true);
        if rebuild {
            self.painter = Some((key, CursorPainter::new(f.device, format)));
        }

        let dt = (f.dt as f32).clamp(0.0, 0.05);
        f.rt.state.phase += dt * 2.8;
        let scale = f.rt.window_scale().max(1.0);
        let logical = (f.size.0 as f32 / scale, f.size.1 as f32 / scale);
        let uniforms = f.rt.state.uniforms(logical);

        if uniforms.meta[3] <= 0.001 {
            if let Some(h) = &f.rt.state.handle {
                h.hide();
            }
            f.rt.state.visible = false;
        }

        if let Some((_, painter)) = &self.painter {
            painter.draw(f.queue, f.encoder, f.target, &uniforms);
        }
    }
}

/// Install the click-through agent cursor overlay onto a Rune `App`.
pub fn install<S: 'static>(app: &mut rune::App<S>) -> OverlayHandle<CursorOverlayState> {
    let spec = OverlaySpec::new("haste-cursor", (1440.0, 900.0), cursor_view)
        .edge(ScreenEdge::Top)
        .margin(0.0)
        .interactive(false)
        .options(OverlayOptions {
            prewarm: true,
            ..OverlayOptions::default()
        })
        .srgb_blend(true)
        .compositor(CursorCompositor::new());
    let handle = app.overlay(spec, CursorOverlayState::default());
    let this = handle.clone();
    handle.update(move |s, _| s.handle = Some(this));
    handle
}
