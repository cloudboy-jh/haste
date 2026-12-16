//! Bottom-center holographic floating pill overlay.
//!
//! - Renders the custom `holo.wgsl` shader underneath Rune's crisp text/controls
//!   via `HoloPillCompositor` (`HoloPainter::draw` + `f.ui.draw_over`).
//! - Listening: moving holographic rim driven by live mic RMS + live streaming
//!   words (left-faded single line, no timer).
//! - Working: steady directional holo sweep + live step status.
//! - Needs approval: expands smoothly into a warm-gold 2-line card.
//! - Draggable anywhere inside its overlay surface; pinnable to stay visible
//!   and accept non-activating clicks (Stop, Approve/Deny, Manage usage, Copy,
//!   Settings) without ever stealing focus.

use crate::holo_painter::{HoloMode, HoloPainter, HoloUniforms};
use crate::icons::{hare_active_pixels, hare_pearl_pixels};
use crate::palette::*;
use haste_core::auth::open_browser;
use haste_core::clipboard;
use haste_core::overlay::PillState;
use haste_core::storage::DevArtifacts;
use rune::compose::{Compositor, Frame};
use rune::tok::{radius, type_};
use rune::{
    col, el, row, spacer, text, Align, Cx, El, OverlayHandle, OverlayOptions, OverlaySpec,
    Pixels, ScreenEdge, Tx,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Logical overlay surface holding the pill + outer holographic glow + drag headroom.
pub const PILL_SURFACE: (f32, f32) = (520.0, 124.0);
pub const HOLO_EFFECT_MARK: u32 = 0x484F_4C4F;
const AUTO_DISMISS: Duration = Duration::from_millis(3800);

#[derive(Clone)]
pub struct PillCallbacks {
    pub on_cancel: Arc<dyn Fn() + Send + Sync>,
    pub on_approve: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_pin_changed: Arc<dyn Fn(bool) + Send + Sync>,
}

impl Default for PillCallbacks {
    fn default() -> Self {
        Self {
            on_cancel: Arc::new(|| {}),
            on_approve: Arc::new(|_| {}),
            on_open_settings: Arc::new(|| {}),
            on_pin_changed: Arc::new(|_| {}),
        }
    }
}

pub struct PillOverlayState {
    pub state: PillState,
    pub pinned: bool,
    pub voice_level: f32,
    pub phase: f32,
    pub width: f32,
    pub height: f32,
    pub drag_offset: (f32, f32),
    pub auto_hide_at: Option<Instant>,
    pub hare_active: Pixels,
    pub hare_pearl: Pixels,
    pub callbacks: PillCallbacks,
    pub handle: Option<OverlayHandle<PillOverlayState>>,
}

impl PillOverlayState {
    pub fn new(pinned: bool, callbacks: PillCallbacks) -> Self {
        Self {
            state: PillState::Idle,
            pinned,
            voice_level: 0.0,
            phase: 0.0,
            width: 240.0,
            height: 44.0,
            drag_offset: (0.0, 0.0),
            auto_hide_at: None,
            hare_active: hare_active_pixels(),
            hare_pearl: hare_pearl_pixels(),
            callbacks,
            handle: None,
        }
    }

    pub fn set_pill_state(&mut self, next: PillState) {
        let terminal = matches!(
            next,
            PillState::Done { .. }
                | PillState::Cancelled
                | PillState::Stuck { .. }
                | PillState::Limit { .. }
                | PillState::Error { .. }
        );
        self.auto_hide_at = if terminal && !self.pinned {
            Some(Instant::now() + AUTO_DISMISS)
        } else {
            None
        };
        self.state = next;
    }

    pub fn is_visible(&self) -> bool {
        self.pinned || !matches!(self.state, PillState::Idle)
    }

    pub fn target_size(&self) -> (f32, f32) {
        match &self.state {
            PillState::Idle => (210.0, 40.0),
            PillState::Listening { partial, .. } => {
                // Grow smoothly with live words, capped at 460 px.
                let chars = partial.chars().count() as f32;
                let w = (210.0 + chars * 7.2).clamp(210.0, 460.0);
                (w, 44.0)
            }
            PillState::Thinking => (240.0, 44.0),
            PillState::ToolRunning { tool } => {
                let label = humanize_tool(tool);
                let w = (130.0 + label.chars().count() as f32 * 7.4).clamp(280.0, 464.0);
                (w, 44.0)
            }
            PillState::NeedsApproval { .. } => (456.0, 88.0),
            PillState::Done { summary, .. } => {
                let w = (250.0 + summary.len() as f32 * 6.4).clamp(280.0, 468.0);
                (w, 46.0)
            }
            PillState::Limit {
                manage_usage_url, ..
            } => {
                if manage_usage_url.is_some() {
                    (456.0, 74.0)
                } else {
                    (380.0, 46.0)
                }
            }
            PillState::Cancelled => (220.0, 42.0),
            PillState::Stuck { .. } | PillState::Error { .. } => (430.0, 48.0),
        }
    }

    pub fn holo_mode(&self) -> HoloMode {
        match self.state {
            PillState::Listening { .. } => HoloMode::Listening,
            PillState::Thinking | PillState::ToolRunning { .. } => HoloMode::Working,
            PillState::NeedsApproval { .. } => HoloMode::Approval,
            PillState::Done { .. } | PillState::Idle => HoloMode::Done,
            PillState::Cancelled | PillState::Stuck { .. } | PillState::Limit { .. } | PillState::Error { .. } => {
                HoloMode::Error
            }
        }
    }

    /// Snap layout immediately (used by headless PNG snapshots).
    pub fn settle_geometry(&mut self) {
        let (w, h) = self.target_size();
        self.width = w;
        self.height = h;
    }

    pub fn uniforms(&self, viewport: (f32, f32), scale: f32) -> HoloUniforms {
        let cx = viewport.0 * 0.5 + self.drag_offset.0;
        let cy = viewport.1 * 0.5 + self.drag_offset.1;
        let radius = if self.height > 60.0 {
            18.0
        } else {
            self.height * 0.5
        };
        let opacity = if self.is_visible() { 1.0 } else { 0.0 };
        HoloUniforms {
            size: [viewport.0, viewport.1, self.width, self.height],
            geom: [cx, cy, radius, scale],
            anim: [
                self.phase,
                self.voice_level,
                self.holo_mode().as_f32(),
                opacity,
            ],
        }
    }
}

fn mini_btn(
    key: &'static str,
    label: &'static str,
    bg: rune::Color,
    fg: rune::Color,
    border_col: rune::Color,
    f: impl Fn(&mut PillOverlayState, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .h(24.0)
        .px(10.0)
        .center()
        .radius(radius::SM)
        .fill(bg)
        .border(1.0, border_col)
        .on_press(f)
        .child(text(label).font(CAPTION).color(fg))
}

pub fn pill_view(s: &PillOverlayState, _cx: &mut Cx<PillOverlayState>) -> El {
    if !s.is_visible() {
        return el().key("pill-hidden").w_full().h_full();
    }

    let (w, h) = (s.width, s.height);
    let active_icon = matches!(
        s.state,
        PillState::Listening { .. } | PillState::Thinking | PillState::ToolRunning { .. }
    );
    let icon_pixels = if active_icon {
        &s.hare_active
    } else {
        &s.hare_pearl
    };

    let pin_label = if s.pinned { "Pinned" } else { "Pin" };
    let pin_fg = if s.pinned { CYAN } else { SLATE_DIM };
    let pin_bg = if s.pinned { CYAN_SOFT } else { TRANSPARENT };
    let pin_border = if s.pinned { CYAN_BORDER } else { OBSIDIAN_BORDER };

    let inner = match &s.state {
        PillState::Idle => row()
            .key("pill-idle")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(18.0).h(18.0).pixels(icon_pixels))
            .child(
                text("Haste ready — hold hotkey")
                    .font(type_::BODY)
                    .color(SLATE_MUTED),
            )
            .child(spacer())
            .child(mini_btn(
                "pill-settings",
                "Settings",
                OBSIDIAN_CARD,
                PEARL_TEXT,
                OBSIDIAN_BORDER,
                |st, _| (st.callbacks.on_open_settings)(),
            ))
            .child(mini_btn(
                "pill-pin",
                pin_label,
                pin_bg,
                pin_fg,
                pin_border,
                toggle_pin,
            )),

        PillState::Listening { locked, partial } => {
            let spoken = partial.trim();
            let display = if spoken.is_empty() {
                if *locked {
                    "Listening (locked)…"
                } else {
                    "Listening…"
                }
            } else {
                spoken
            };
            let text_col = if spoken.is_empty() {
                SLATE_MUTED
            } else {
                PEARL_TEXT
            };

            let mut r = row()
                .key("pill-listening")
                .w(w)
                .h(h)
                .px(16.0)
                .center_y()
                .gap(10.0)
                .child(el().w(18.0).h(18.0).pixels(icon_pixels))
                .child(
                    row()
                        .key("live-words-clip")
                        .grow(1.0)
                        .clip_fade_x(18.0)
                        .center_y()
                        .child(text(display).font(type_::BODY).color(text_col)),
                );
            if *locked {
                r = r.child(
                    el().key("lock-dot")
                        .w(8.0)
                        .h(8.0)
                        .radius(4.0)
                        .fill(CYAN),
                );
            }
            r
        }

        PillState::Thinking => row()
            .key("pill-thinking")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(18.0).h(18.0).pixels(icon_pixels))
            .child(text("Thinking…").font(type_::BODY).color(PEARL_TEXT))
            .child(spacer())
            .child(mini_btn(
                "pill-stop",
                "Stop",
                CORAL_SOFT,
                CORAL,
                CORAL,
                |st, _| (st.callbacks.on_cancel)(),
            )),

        PillState::ToolRunning { tool } => row()
            .key("pill-tool")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(18.0).h(18.0).pixels(icon_pixels))
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .clip_fade_x(14.0)
                    .center_y()
                    .child(
                        text(humanize_tool(tool))
                            .font(type_::BODY)
                            .color(PEARL_TEXT),
                    ),
            )
            .child(mini_btn(
                "pill-stop",
                "Stop",
                CORAL_SOFT,
                CORAL,
                CORAL,
                |st, _| (st.callbacks.on_cancel)(),
            )),

        PillState::NeedsApproval { action } => col()
            .key("pill-approval")
            .w(w)
            .h(h)
            .px(16.0)
            .py(10.0)
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        el().w(8.0)
                            .h(8.0)
                            .radius(4.0)
                            .fill(GOLD),
                    )
                    .child(
                        text("Approval needed")
                            .font(type_::LABEL)
                            .color(GOLD),
                    )
                    .child(
                        row()
                            .grow(1.0)
                            .min_w(0.0)
                            .clip_fade_x(14.0)
                            .child(text(action.as_str()).font(type_::BODY).color(PEARL_TEXT)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        text("Hold hotkey and say \"yes\" or \"no\"")
                            .font(CAPTION)
                            .color(SLATE_MUTED),
                    )
                    .child(spacer())
                    .child(mini_btn(
                        "pill-deny",
                        "No",
                        CORAL_SOFT,
                        CORAL,
                        CORAL,
                        |st, _| (st.callbacks.on_approve)(false),
                    ))
                    .child(mini_btn(
                        "pill-approve",
                        "Yes",
                        GOLD_SOFT,
                        GOLD,
                        GOLD_BORDER,
                        |st, _| (st.callbacks.on_approve)(true),
                    )),
            ),

        PillState::Done { summary, artifacts } => {
            let has_artifacts = !artifacts.is_empty();
            let artifacts_copy = artifacts.clone();
            let summary_copy = summary.clone();
            let mut r = row()
                .key("pill-done")
                .w(w)
                .h(h)
                .px(16.0)
                .center_y()
                .gap(10.0)
                .child(el().w(8.0).h(8.0).radius(4.0).fill(CYAN))
                .child(
                    row()
                        .grow(1.0)
                        .clip_fade_x(14.0)
                        .child(text(summary.as_str()).font(type_::BODY).color(PEARL_TEXT)),
                );
            if has_artifacts {
                r = r.child(mini_btn(
                    "pill-copy",
                    "Copy",
                    CYAN_SOFT,
                    CYAN,
                    CYAN_BORDER,
                    move |_, _| copy_artifacts(&summary_copy, &artifacts_copy),
                ));
            }
            r.child(mini_btn(
                "pill-pin-done",
                pin_label,
                pin_bg,
                pin_fg,
                pin_border,
                toggle_pin,
            ))
        }

        PillState::Limit {
            reason,
            manage_usage_url,
        } => {
            if let Some(url) = manage_usage_url.clone() {
                col()
                    .key("pill-limit-usage")
                    .w(w)
                    .h(h)
                    .px(16.0)
                    .py(10.0)
                    .gap(6.0)
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(8.0)
                            .child(el().w(8.0).h(8.0).radius(4.0).fill(CORAL))
                            .child(text(reason.as_str()).font(type_::BODY).color(PEARL_TEXT)),
                    )
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(8.0)
                            .child(
                                text("ChatGPT plan allowance reached")
                                    .font(CAPTION)
                                    .color(SLATE_MUTED),
                            )
                            .child(spacer())
                            .child(mini_btn(
                                "pill-manage-usage",
                                "Manage usage",
                                CYAN_SOFT,
                                CYAN,
                                CYAN_BORDER,
                                move |_, _| {
                                    let _ = open_browser(&url);
                                },
                            )),
                    )
            } else {
                row()
                    .key("pill-limit")
                    .w(w)
                    .h(h)
                    .px(16.0)
                    .center_y()
                    .gap(10.0)
                    .child(el().w(8.0).h(8.0).radius(4.0).fill(CORAL))
                    .child(text(reason.as_str()).font(type_::BODY).color(PEARL_TEXT))
            }
        }

        PillState::Cancelled => row()
            .key("pill-cancelled")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(8.0).h(8.0).radius(4.0).fill(SLATE_MUTED))
            .child(text("Cancelled").font(type_::BODY).color(SLATE_MUTED)),

        PillState::Stuck { note } => row()
            .key("pill-stuck")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(8.0).h(8.0).radius(4.0).fill(CORAL))
            .child(
                row()
                    .grow(1.0)
                    .clip_fade_x(12.0)
                    .child(text(format!("Stuck: {note}")).font(type_::BODY).color(PEARL_TEXT)),
            ),

        PillState::Error { message } => row()
            .key("pill-error")
            .w(w)
            .h(h)
            .px(16.0)
            .center_y()
            .gap(10.0)
            .child(el().w(8.0).h(8.0).radius(4.0).fill(CORAL))
            .child(
                row()
                    .grow(1.0)
                    .clip_fade_x(12.0)
                    .child(text(message.as_str()).font(type_::BODY).color(CORAL)),
            ),
    };

    // Full-surface custom WGSL holographic backdrop behind the centered pill UI.
    rune::effect(HOLO_EFFECT_MARK)
        .key("pill-root")
        .w_full()
        .h_full()
        .center()
        .child(
            el().key("pill-drag-box")
                .w(w)
                .h(h)
                .on_drag(|st: &mut PillOverlayState, drag, _| {
                    let dx = drag.dx.clamp(-32.0, 32.0);
                    let dy = drag.dy.clamp(-18.0, 18.0);
                    st.drag_offset = (dx, dy);
                })
                .child(inner),
        )
}

fn toggle_pin(st: &mut PillOverlayState, _tx: &mut Tx) {
    st.pinned = !st.pinned;
    if st.pinned {
        st.auto_hide_at = None;
    }
    (st.callbacks.on_pin_changed)(st.pinned);
}

fn copy_artifacts(summary: &str, artifacts: &DevArtifacts) {
    let md = artifacts.to_markdown("Haste run", summary);
    let _ = clipboard::copy_text(&md);
}
fn humanize_tool(tool: &str) -> String {
    match tool {
        "cdp_navigate" => "Navigating browser via CDP…".into(),
        "cdp_snapshot" => "Reading page DOM via CDP…".into(),
        "cdp_click" => "Clicking in browser via CDP…".into(),
        "cdp_type" => "Typing in browser via CDP…".into(),
        "cdp_logs" => "Collecting console & network logs…".into(),
        "cdp_screenshot" => "Capturing browser screenshot…".into(),
        "compi_list_threads" => "Checking Compi sessions…".into(),
        "compi_send_message" => "Sending update to Compi…".into(),
        "get_window_state" => "Inspecting window accessibility tree…".into(),
        "run_steps" => "Running background actions…".into(),
        other => format!("Running {other}…"),
    }
}

pub struct HoloPillCompositor {
    painter: Option<(rune::compose::DeviceKey, HoloPainter)>,
}

impl HoloPillCompositor {
    pub fn new() -> Self {
        Self { painter: None }
    }
}

impl Default for HoloPillCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compositor<PillOverlayState> for HoloPillCompositor {
    fn render(&mut self, f: &mut Frame<'_, PillOverlayState>) {
        let key = f.device_key();
        let format = f.format;
        let rebuild = self
            .painter
            .as_ref()
            .map(|(k, p)| *k != key || p.format != format)
            .unwrap_or(true);
        if rebuild {
            self.painter = Some((key, HoloPainter::new(f.device, format)));
        }

        // Auto-hide terminal states after 3.8 s unless pinned.
        if let Some(deadline) = f.rt.state.auto_hide_at {
            if Instant::now() >= deadline && !f.rt.state.pinned {
                f.rt.state.auto_hide_at = None;
                f.rt.state.state = PillState::Idle;
                if let Some(h) = &f.rt.state.handle {
                    h.hide();
                }
            }
        }

        // Smooth animation step: holo phase accelerates with live voice amplitude.
        let dt = (f.dt as f32).clamp(0.0, 0.05);
        let speed = match f.rt.state.holo_mode() {
            HoloMode::Listening => 1.8 + f.rt.state.voice_level * 4.2,
            HoloMode::Working => 2.2,
            HoloMode::Approval => 1.6,
            HoloMode::Done | HoloMode::Error => 0.4,
        };
        f.rt.state.phase += dt * speed;

        // Exponential spring smoothing toward target capsule size.
        let (tw, th) = f.rt.state.target_size();
        let alpha = 1.0 - (-dt * 14.0).exp();
        f.rt.state.width += (tw - f.rt.state.width) * alpha;
        f.rt.state.height += (th - f.rt.state.height) * alpha;

        let scale = f.rt.window_scale().max(1.0);
        let logical = (f.size.0 as f32 / scale, f.size.1 as f32 / scale);
        let uniforms = f.rt.state.uniforms(logical, scale);

        if let Some((_, painter)) = &self.painter {
            painter.write_uniforms(f.queue, &uniforms);
        }
        f.prepare_ui();
        let clear = [0.0, 0.0, 0.0, 0.0];
        let painter_ref = self.painter.as_ref().map(|(_, p)| p);
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
            if site.mark == HOLO_EFFECT_MARK {
                if let Some(painter) = painter_ref {
                    painter.draw_in_pass(pass);
                }
            }
        });
    }
}

/// Install the bottom-center holographic pill overlay onto a Rune `App`.
pub fn install<S: 'static>(
    app: &mut rune::App<S>,
    pinned: bool,
    callbacks: PillCallbacks,
) -> OverlayHandle<PillOverlayState> {
    let spec = OverlaySpec::new("haste-pill", PILL_SURFACE, pill_view)
        .edge(ScreenEdge::Bottom)
        .margin(20.0)
        .align(Align::Center)
        .interactive(true)
        .options(OverlayOptions {
            prewarm: true,
            ..OverlayOptions::default()
        })
        .srgb_blend(true)
        .compositor(HoloPillCompositor::new());

    let handle = app.overlay(spec, PillOverlayState::new(pinned, callbacks));
    let this = handle.clone();
    handle.update(move |s, _| s.handle = Some(this));
    if pinned {
        handle.show();
    }
    handle
}
