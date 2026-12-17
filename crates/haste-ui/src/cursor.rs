//! Non-activating indicator for agent actions. Desktop targets are physical
//! pixels; the flight, trail and hotspot are all in display-local points.

use haste_core::storage::PillConfig;
use rune::compose::{Compositor, Frame};
use rune::wgpu;
use rune::{
    el, Cx, DisplayTarget, El, KeyPolicy, OverlayHandle, OverlayInput, OverlayOptions,
    OverlayPlacement, OverlaySpec,
};
use std::time::Duration;

pub const CURSOR_GLIDE_DURATION: Duration = Duration::from_millis(130);
pub const CURSOR_FADE_DELAY: Duration = Duration::from_millis(650);
const ENTER_SECONDS: f32 = 0.105;
const EXIT_SECONDS: f32 = 0.16;
const TRAIL_SEGMENTS: usize = 16;
const TRAIL_SECONDS: f32 = 0.085;
const CLICK_SECONDS: f32 = 0.23;
type Point = (f32, f32);

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CursorUniforms {
    meta: [f32; 4],
    pointer: [f32; 4],
    flow: [f32; 4],
    click: f32,
    scale: f32,
    holographic: f32,
    segments: u32,
    // Newest first: position, accumulated distance, time-based opacity.
    trail: [[f32; 4]; TRAIL_SEGMENTS + 1],
}

const _: () = assert!(std::mem::size_of::<CursorUniforms>() == 64 + 16 * (TRAIL_SEGMENTS + 1));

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
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("foil.wgsl"), "\n", include_str!("cursor.wgsl")).into(),
            ),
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
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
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
        // SAFETY: repr(C), initialized 32-bit scalars/arrays and no padding (asserted above).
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
        // Rasterize only a narrow strip along the curve and a small hotspot quad.
        // The rest of the monitor costs just the transparent attachment clear.
        if uniforms.meta[3] > 0.0 {
            if uniforms.segments > 0 {
                pass.draw(0..2 * (uniforms.segments + 1), 0..1);
            }
            pass.draw(0..4, 1..2);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Flight {
    from: Point,
    to: Point,
    momentum: Point,
    bend: Point,
    seconds: f32,
}

impl Flight {
    fn new(from: Point, to: Point, velocity: Point, bounds: Point) -> Self {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let distance = dx.hypot(dy);
        if distance < 0.5 {
            return Self::landed(to);
        }
        let seconds =
            (CURSOR_GLIDE_DURATION.as_secs_f32() + (distance - 600.0) / 20_000.0).clamp(0.1, 0.15);

        // A quartic Bézier: inherit the interrupted flight's tangent, bank
        // perpendicular to the chord, then double the endpoint for zero landing
        // speed. Keep both free controls on-screen, including during reversals.
        // A reversal must not kick farther away from the new destination.
        let carry = if velocity.0 * dx + velocity.1 * dy > 0.0 {
            (seconds * 0.25).min(distance * 0.28 / velocity.0.hypot(velocity.1).max(1.0))
        } else {
            0.0
        };
        let lift = (0.24 * distance).min(92.0) / distance * dx.signum();
        let axis = |a: f32, b: f32, v: f32, normal: f32, limit: f32| {
            let mid = (a + b) * 0.5;
            let first = (a + v * carry).clamp(0.0, limit);
            let second = (mid + normal * lift).clamp(0.0, limit);
            (4.0 * (first - a), 6.0 * (second - mid))
        };
        let (mx, bx) = axis(from.0, to.0, velocity.0, dy, bounds.0);
        let (my, by) = axis(from.1, to.1, velocity.1, -dx, bounds.1);
        Self {
            from,
            to,
            momentum: (mx, my),
            bend: (bx, by),
            seconds,
        }
    }

    fn landed(to: Point) -> Self {
        Self {
            from: to,
            to,
            ..Default::default()
        }
    }

    fn position(&self, elapsed: f32) -> Point {
        if elapsed >= self.seconds {
            return self.to;
        }
        let t = elapsed / self.seconds;
        let q = 1.0 - t;
        let axis =
            |a, b, m, k| a + (b - a) * (t * t * (3.0 - 2.0 * t)) + t * q * q * (q * m + t * k);
        (
            axis(self.from.0, self.to.0, self.momentum.0, self.bend.0),
            axis(self.from.1, self.to.1, self.momentum.1, self.bend.1),
        )
    }

    fn velocity(&self, elapsed: f32) -> Point {
        if elapsed >= self.seconds {
            return (0.0, 0.0);
        }
        let t = elapsed / self.seconds;
        let q = 1.0 - t;
        let axis = |a, b, m, k| {
            (6.0 * t * q * (b - a) + q * q * (1.0 - 4.0 * t) * m + 2.0 * t * q * (q - t) * k)
                / self.seconds
        };
        (
            axis(self.from.0, self.to.0, self.momentum.0, self.bend.0),
            axis(self.from.1, self.to.1, self.momentum.1, self.bend.1),
        )
    }
}

impl CursorUniforms {
    /// Sample the same flight and lens as the live compositor on a fixed clock.
    pub(crate) fn snapshot(viewport: Point, scale: f32, elapsed: f32) -> Self {
        let mut state = CursorOverlayState::default();
        state.start(Flight::new(
            (viewport.0 * 0.06, viewport.1 * 0.77),
            (viewport.0 * 0.61, viewport.1 * 0.42),
            (0.0, 0.0),
            viewport,
        ));
        state.confirm_click(0.0);
        state.phase = elapsed * 2.7;
        state.uniforms(viewport, scale, elapsed)
    }
}

enum Launch {
    Action(Point),
    Confirmed(Point),
    Preview,
}

pub struct CursorOverlayState {
    flight: Flight,
    previous: Option<(Flight, f32)>,
    elapsed: f32,
    // Flight time and opacity at the last reveal, redirect or late confirmation.
    entry: (f32, f32),
    pending_click: Option<Point>,
    click_at: Option<f32>,
    phase: f32,
    visible: bool,
    handle: Option<OverlayHandle<CursorOverlayState>>,
    enabled: bool,
    holographic: bool,
    reduce_motion: bool,
    system_reduce_motion: bool,
    display: DisplayTarget,
    placed: bool,
    launch: Option<Launch>,
    preview_return: Option<Point>,
}

impl Default for CursorOverlayState {
    fn default() -> Self {
        Self {
            flight: Flight::default(),
            previous: None,
            pending_click: None,
            click_at: None,
            elapsed: 0.0,
            entry: (0.0, 0.0),
            phase: 0.0,
            visible: false,
            handle: None,
            enabled: true,
            holographic: true,
            reduce_motion: false,
            system_reduce_motion: false,
            display: DisplayTarget::Primary,
            placed: false,
            launch: None,
            preview_return: None,
        }
    }
}

impl CursorOverlayState {
    fn reduced(&self) -> bool {
        self.reduce_motion || self.system_reduce_motion
    }

    fn hide(&mut self) {
        self.visible = false;
        self.launch = None;
        self.preview_return = None;
        self.click_at = None;
        self.previous = None;
        if let Some(handle) = &self.handle {
            handle.hide();
        }
    }

    fn start(&mut self, flight: Flight) {
        self.flight = flight;
        self.elapsed = 0.0;
        self.entry = (0.0, 0.0);
        self.visible = true;
        self.click_at = None;
        self.previous = None;
    }

    fn retarget(&mut self, to: Point, bounds: Point, elapsed: f32) {
        let old = self.flight;
        let opacity = self.opacity(elapsed);
        let flight = Flight::new(old.position(elapsed), to, old.velocity(elapsed), bounds);
        self.start(flight);
        self.entry.1 = opacity;
        if elapsed < old.seconds + TRAIL_SECONDS {
            self.previous = Some((old, elapsed));
        }
    }

    fn confirm_click(&mut self, elapsed: f32) {
        if !self.reduced() {
            if elapsed > self.fade_start() {
                self.entry = (elapsed, self.opacity(elapsed));
            }
            self.click_at = Some(elapsed.max(self.flight.seconds));
        }
    }

    fn fade_start(&self) -> f32 {
        self.click_at.unwrap_or(self.flight.seconds) + CURSOR_FADE_DELAY.as_secs_f32()
    }

    fn opacity(&self, elapsed: f32) -> f32 {
        if self.reduced() {
            return if elapsed < self.fade_start() {
                1.0
            } else {
                0.0
            };
        }
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        if elapsed >= self.fade_start() {
            let left = 1.0 - (elapsed - self.fade_start()) / EXIT_SECONDS;
            return ease(left.max(0.0));
        }
        let (start, from) = self.entry;
        let t = ((elapsed - start) / ENTER_SECONDS).clamp(0.0, 1.0);
        from + (1.0 - from) * ease(t)
    }

    fn advance(&mut self, (w, h): Point, dt: f32) {
        // Start the clock after any display change, surface creation and prewarm.
        if let Some(launch) = self.launch.take() {
            self.preview_return = None;
            match launch {
                Launch::Action(to) | Launch::Confirmed(to) => {
                    if self.visible {
                        self.retarget(to, (w, h), self.elapsed);
                    } else if matches!(launch, Launch::Confirmed(_)) && self.flight.to == to {
                        // A slow tool can finish after its pointer has already faded.
                        self.start(Flight::landed(to));
                    } else {
                        let dx = (w * 0.3).min(220.0);
                        let dy = (h * 0.2).min(64.0);
                        let from = (
                            to.0 + if to.0 < w * 0.5 { dx } else { -dx },
                            to.1 + if to.1 < h * 0.7 { dy } else { -dy },
                        );
                        self.start(Flight::new(from, to, (0.0, 0.0), (w, h)));
                    }
                    if matches!(launch, Launch::Confirmed(_)) {
                        self.confirm_click(0.0);
                    }
                }
                Launch::Preview => {
                    let mid = (w * 0.5, h * 0.5);
                    let dx = (w * 0.28).min(220.0);
                    let dy = (h * 0.17).min(76.0);
                    if self.reduced() {
                        self.start(Flight::landed(mid));
                    } else {
                        let to = (mid.0 + dx, mid.1 - dy);
                        if self.visible {
                            self.retarget(to, (w, h), self.elapsed);
                        } else {
                            self.start(Flight::new(
                                (mid.0 - dx, mid.1 + dy),
                                to,
                                (0.0, 0.0),
                                (w, h),
                            ));
                        }
                        self.preview_return = Some(mid);
                    }
                }
            }
        } else {
            // Only consume time between rendered frames. A queued redirect starts
            // at the last presented tip, not where the old flight would be now.
            self.elapsed += dt;
        }
        if self.reduced() {
            // Preserve time already spent at the destination. Enabling
            // reduced motion during fade-out must not re-light the cursor.
            self.elapsed = (self.elapsed - self.click_at.unwrap_or(self.flight.seconds)).max(0.0);
            self.flight = Flight::landed(self.flight.to);
            self.entry = (0.0, 1.0);
            self.previous = None;
            self.click_at = None;
            self.preview_return = None;
        } else {
            if self.holographic {
                self.phase = (self.phase + dt * 2.7) % std::f32::consts::TAU;
            }
            if let Some(to) = self.preview_return {
                if self.elapsed >= self.flight.seconds + 0.32 {
                    self.preview_return = None;
                    self.retarget(to, (w, h), self.elapsed);
                    self.confirm_click(0.0);
                }
            }
        }
        // Zero opacity on the first frame is the beginning, not the end.
        let exit = if self.reduced() { 0.0 } else { EXIT_SECONDS };
        if self.elapsed >= self.fade_start() + exit {
            self.hide();
        }
    }

    fn past_position(&self, time: f32) -> Point {
        if time >= 0.0 {
            self.flight.position(time)
        } else if let Some((previous, cutoff)) = self.previous {
            previous.position((cutoff + time).max(0.0))
        } else {
            self.flight.from
        }
    }

    fn uniforms(&self, viewport: Point, scale: f32, elapsed: f32) -> CursorUniforms {
        let arrived = elapsed - self.flight.seconds;
        let age = elapsed - self.click_at.unwrap_or(self.flight.seconds);
        let opacity = self.opacity(elapsed);
        if !self.visible || opacity <= 0.0 {
            return CursorUniforms::default();
        }
        let tip = self.flight.position(elapsed);
        let mut u = CursorUniforms {
            meta: [viewport.0, viewport.1, self.phase, opacity],
            pointer: [
                tip.0,
                tip.1,
                if self.flight.to.0 > viewport.0 - 23.0 {
                    -1.0
                } else {
                    1.0
                },
                if self.flight.to.1 > viewport.1 - 28.0 {
                    -1.0
                } else {
                    1.0
                },
            ],
            scale,
            holographic: self.holographic as u8 as f32,
            ..Default::default()
        };
        if self.reduced() {
            return u;
        }
        if self.click_at.is_some() && (0.0..CLICK_SECONDS).contains(&age) {
            u.click = age / CLICK_SECONDS;
        }

        // Sample the path in time, not frames. The wake keeps moving after
        // touchdown and follows the old curve through an interrupted glide.
        let head = elapsed.min(self.flight.seconds);
        if self.flight.seconds > 0.0 && arrived < 0.13 {
            let past = self.past_position(head - 0.038);
            let (dx, dy) = (tip.0 - past.0, tip.1 - past.1);
            let travel = dx.hypot(dy);
            let settle = (arrived / 0.13).max(0.0);
            let pull = travel / (travel + 24.0) * (1.0 - settle).powi(2);
            u.flow = [dx / travel.max(0.01), dy / travel.max(0.01), pull, settle];
        }
        if arrived >= TRAIL_SECONDS || (self.flight.seconds == 0.0 && self.previous.is_none()) {
            return u;
        }
        let start = if self.previous.is_some() {
            elapsed - TRAIL_SECONDS
        } else {
            (elapsed - TRAIL_SECONDS).max(0.0)
        };
        let mut last = tip;
        let mut length = 0.0;
        u.trail[0] = [tip.0, tip.1, 0.0, 1.0 - arrived.max(0.0) / TRAIL_SECONDS];
        for i in 1..=TRAIL_SEGMENTS {
            let time = head + (start - head) * (i as f32 / TRAIL_SEGMENTS as f32);
            let point = self.past_position(time);
            let (dx, dy) = (point.0 - last.0, point.1 - last.1);
            let step = dx.hypot(dy);
            if step < 0.01 {
                continue;
            }
            let portion = ((165.0 - length) / step).min(1.0);
            length += step * portion;
            last = (last.0 + dx * portion, last.1 + dy * portion);
            u.segments += 1;
            u.trail[u.segments as usize] = [
                last.0,
                last.1,
                length,
                (1.0 - (elapsed - time) / TRAIL_SECONDS).max(0.0),
            ];
            if portion < 1.0 || length >= 165.0 {
                break;
            }
        }
        u
    }
}

pub fn configure(handle: &OverlayHandle<CursorOverlayState>, config: &PillConfig) {
    let (enabled, holographic, reduce_motion) =
        (config.show_cursor, config.holographic, config.reduce_motion);
    handle.update(move |s, _| {
        s.enabled = enabled;
        s.holographic = holographic;
        s.reduce_motion = reduce_motion;
        if !enabled {
            s.pending_click = None;
            s.hide();
        }
    });
}

fn local_target(display: rune::Display, x: f32, y: f32) -> Option<(DisplayTarget, Point)> {
    // Subtract the physical origin *before* applying this monitor's scale.
    let x = x - display.position.0 as f32;
    let y = y - display.position.1 as f32;
    if !(0.0..display.size.0 as f32).contains(&x) || !(0.0..display.size.1 as f32).contains(&y) {
        return None;
    }
    let scale = display.scale as f32;
    let target = display.id.map(DisplayTarget::Id).unwrap_or_default();
    Some((target, (x / scale, y / scale)))
}

/// Called from the agent thread with global physical desktop coordinates.
pub fn move_to(handle: &OverlayHandle<CursorOverlayState>, x: f32, y: f32) {
    handle.update(move |s, _| {
        if !s.enabled {
            return;
        }
        s.pending_click = None;
        // Rune's monitor list is UI-thread-only. A gap between displays has no target.
        let Some((display, point)) = rune::displays()
            .into_iter()
            .find_map(|d| local_target(d, x, y))
        else {
            s.hide();
            return;
        };
        route(s, display, Launch::Action(point));
        s.pending_click = Some((x, y));
    });
}

/// Only a successful click, not a movement or a failed tool, triggers the lens.
pub fn click_at(handle: &OverlayHandle<CursorOverlayState>, x: f32, y: f32) {
    handle.update(move |s, _| {
        // Confirmation can arrive before the first frame or after fade-out.
        // Match the original desktop pixels, not rounded display-local points.
        if s.pending_click != Some((x, y)) {
            return;
        }
        s.pending_click = None;
        if s.reduced() {
            return;
        }
        if let Some(Launch::Action(point)) = s.launch {
            s.launch = Some(Launch::Confirmed(point));
        } else if s.visible {
            s.confirm_click(s.elapsed);
        } else {
            let display = s.display.clone();
            let point = s.flight.to;
            route(s, display, Launch::Confirmed(point));
        }
    });
}

/// Demonstrate motion and click feedback without injecting input.
pub fn preview(handle: &OverlayHandle<CursorOverlayState>) {
    handle.update(|s, _| {
        if !s.enabled {
            return;
        }
        let displays = rune::displays();
        let display = match crate::dev_display::index(&displays) {
            Some(i) => match displays[i].id.clone() {
                Some(id) => DisplayTarget::Id(id),
                None if displays[i].primary => DisplayTarget::Primary,
                None => return,
            },
            None => DisplayTarget::UnderPointer,
        };
        s.pending_click = None;
        route(s, display, Launch::Preview);
    });
}

fn route(state: &mut CursorOverlayState, display: DisplayTarget, launch: Launch) {
    state.launch = Some(launch);
    if state.visible && state.display == display {
        return;
    }
    // A fading flight on another display must not issue a late hide after show.
    state.visible = false;
    state.placed = false;
    state.display = display.clone();
    state.preview_return = None;
    let Some(handle) = &state.handle else { return };
    handle.set_display(display.clone());
    handle.show();
    // Rune applies placement requests before draining the next update queue.
    // Keep the new local coordinates off the previous monitor until that turn.
    handle.update(move |s, _| {
        if s.display == display {
            s.placed = true;
        }
    });
}

fn cursor_view(_s: &CursorOverlayState, _cx: &mut Cx<CursorOverlayState>) -> El {
    el().w_full().h_full()
}

pub struct CursorCompositor {
    painter: Option<(rune::compose::DeviceKey, CursorPainter)>,
    animating: bool,
}

impl CursorCompositor {
    pub fn new() -> Self {
        Self {
            painter: None,
            animating: false,
        }
    }
}

impl Default for CursorCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compositor<CursorOverlayState> for CursorCompositor {
    fn animating(&self) -> bool {
        self.animating
    }

    fn release_gpu(&mut self) {
        self.painter = None;
    }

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

        let scale = f.rt.window_scale();
        let logical = (f.size.0 as f32 / scale, f.size.1 as f32 / scale);
        let reduced = f.rt.reduced_motion();
        let state = &mut f.rt.state;
        state.system_reduce_motion = reduced;
        if state.visible || (state.placed && state.launch.is_some()) {
            state.advance(logical, (f.dt as f32).clamp(0.0, 0.05));
        }
        let uniforms = state.uniforms(logical, scale, state.elapsed);
        self.animating = state.visible;

        if let Some((_, painter)) = &self.painter {
            painter.draw(f.queue, f.encoder, f.target, &uniforms);
        }
    }
}

/// Install the click-through agent cursor overlay onto a Rune `App`.
pub fn install<S: 'static>(app: &mut rune::App<S>) -> OverlayHandle<CursorOverlayState> {
    let spec = OverlaySpec::new("haste-cursor", (1.0, 1.0), cursor_view)
        .interactive(false)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            input: OverlayInput::None,
            keys: KeyPolicy::None,
            exclude_from_capture: true,
            // The first flight starts its own clock after surface creation.
            // Don't allocate a hidden monitor-sized swapchain at Windows startup.
            prewarm: !cfg!(windows),
            ..OverlayOptions::default()
        })
        .srgb_blend(true)
        .compositor(CursorCompositor::new());
    let handle = app.overlay(spec, CursorOverlayState::default());
    let this = handle.clone();
    handle.update(move |s, _| s.handle = Some(this));
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_and_fade_survive_zero_first_frame_and_interrupted_exit() {
        let viewport = (1200.0, 800.0);
        let to = (570.0, 420.0);
        let mut cursor = CursorOverlayState {
            launch: Some(Launch::Action(to)),
            ..Default::default()
        };
        cursor.advance(viewport, 0.05);
        assert!(cursor.visible);
        assert_eq!(cursor.opacity(cursor.elapsed), 0.0);
        cursor.advance(viewport, ENTER_SECONDS / 2.0);
        let partial = cursor.opacity(cursor.elapsed);
        assert!(partial > 0.0 && partial < 1.0);
        let shown_tip = cursor.flight.position(cursor.elapsed);
        cursor.launch = Some(Launch::Action((100.0, 100.0)));
        cursor.advance(viewport, 0.016);
        assert_eq!(cursor.flight.from, shown_tip);
        assert_eq!(cursor.opacity(0.0), partial);
        cursor.advance(viewport, cursor.fade_start());
        assert_eq!(cursor.opacity(cursor.elapsed), 1.0);
        cursor.advance(viewport, EXIT_SECONDS * 0.5);
        let fading = cursor.opacity(cursor.elapsed);
        assert!(fading > 0.0 && fading < 1.0);
        cursor.launch = Some(Launch::Action(to));
        cursor.advance(viewport, 0.016);
        assert_eq!(cursor.opacity(0.0), fading);
        cursor.advance(viewport, 0.02);
        assert!(cursor.opacity(cursor.elapsed) > fading);
        cursor.advance(viewport, cursor.fade_start() + EXIT_SECONDS);
        assert!(!cursor.visible);
        assert_eq!(cursor.uniforms(viewport, 1.0, cursor.elapsed).meta[3], 0.0);
    }

    #[test]
    fn late_click_relights_the_landed_tip_without_flashing_to_full() {
        let mut cursor = CursorOverlayState::default();
        cursor.start(Flight::landed((20.0, 40.0)));
        let now = cursor.fade_start() + EXIT_SECONDS * 0.6;
        let alpha = cursor.opacity(now);
        cursor.confirm_click(now);
        assert_eq!(cursor.opacity(now), alpha);
        assert!(cursor.opacity(now + 0.03) > alpha);
        assert_eq!(cursor.opacity(now + 0.2), 1.0);
        assert_eq!(cursor.opacity(now + 1.0), 0.0);
    }

    #[test]
    fn reducing_motion_during_exit_does_not_restart_the_hold() {
        let viewport = (1200.0, 800.0);
        let mut cursor = CursorOverlayState::default();
        cursor.start(Flight::new(
            (0.0, 0.0),
            (400.0, 200.0),
            (0.0, 0.0),
            viewport,
        ));
        cursor.advance(viewport, cursor.fade_start() + 0.04);
        assert!(cursor.visible && cursor.opacity(cursor.elapsed) < 1.0);
        cursor.system_reduce_motion = true;
        cursor.advance(viewport, 0.01);
        assert!(!cursor.visible);
    }

    #[test]
    fn reversing_flight_never_overshoots_in_the_old_direction() {
        let from = (400.0, 200.0);
        let to = (200.0, 200.0);
        let flight = Flight::new(from, to, (5000.0, 0.0), (800.0, 600.0));
        let mut previous = from.0;
        for step in 0..=16 {
            let x = flight.position(flight.seconds * step as f32 / 16.0).0;
            assert!(x <= previous && x >= to.0);
            previous = x;
        }
    }

    #[test]
    fn scaled_secondary_display_left_of_primary_excludes_shared_edge() {
        let screen = rune::Display {
            id: None,
            name: None,
            position: (-2400, -300),
            size: (2400, 1500),
            scale: 1.5,
            primary: false,
        };
        assert_eq!(
            local_target(screen.clone(), -2250.0, 0.0).unwrap().1,
            (100.0, 200.0)
        );
        assert!(local_target(screen.clone(), 0.0, 0.0).is_none());
        assert!(local_target(screen, -10.0, 1200.0).is_none());
    }

    #[test]
    fn reduced_motion_lands_immediately_without_ripple_or_trail() {
        let mut cursor = CursorOverlayState {
            reduce_motion: true,
            launch: Some(Launch::Confirmed((900.0, 600.0))),
            ..Default::default()
        };
        cursor.advance((1200.0, 800.0), 0.0);
        let frame = cursor.uniforms((1200.0, 800.0), 1.5, 0.025);
        assert_eq!(&frame.pointer[..2], &[900.0, 600.0]);
        assert_eq!(frame.click, 0.0);
        assert_eq!(frame.segments, 0);
    }

    #[test]
    fn click_waits_for_arrival_and_does_not_follow_a_redirect() {
        let viewport = (960.0, 540.0);
        let mut cursor = CursorOverlayState::default();
        cursor.start(Flight::new(
            (40.0, 180.0),
            (520.0, 96.0),
            (0.0, 0.0),
            viewport,
        ));
        let arrival = cursor.flight.seconds;
        assert_eq!(cursor.uniforms(viewport, 1.0, arrival + 0.03).click, 0.0);
        cursor.confirm_click(0.0);
        assert_eq!(cursor.uniforms(viewport, 1.0, arrival - 0.01).click, 0.0);
        let landed = cursor.uniforms(viewport, 1.0, arrival + 0.03);
        assert!(landed.click > 0.0);
        assert_eq!(&landed.pointer[..2], &[520.0, 96.0]);
        cursor.retarget((100.0, 220.0), viewport, arrival + 0.04);
        assert_eq!(cursor.uniforms(viewport, 1.0, 0.02).click, 0.0);
    }

    #[test]
    fn midflight_redirect_keeps_position_velocity_and_wake() {
        let viewport = (1920.0, 1080.0);
        let mut cursor = CursorOverlayState::default();
        cursor.start(Flight::new(
            (100.0, 520.0),
            (500.0, 520.0),
            (0.0, 0.0),
            viewport,
        ));
        let t = cursor.flight.seconds * 0.5;
        let old = cursor.flight;
        cursor.retarget((1400.0, 150.0), viewport, t);
        assert_eq!(cursor.flight.position(0.0), old.position(t));
        let (vx, vy) = cursor.flight.velocity(0.0);
        let (ox, oy) = old.velocity(t);
        assert!((vx - ox).hypot(vy - oy) < 0.01);
        let frame = cursor.uniforms(viewport, 1.0, 0.0);
        assert!(frame.segments > 0);
        assert!(frame.trail[frame.segments as usize][2] <= 165.001);
    }
}
