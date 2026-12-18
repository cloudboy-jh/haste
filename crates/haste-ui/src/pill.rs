//! Non-activating status pill. Rune owns the content, layout spring and input
//! regions. The shader follows the rectangle Rune actually drew this frame.

mod motion;
mod tasks;

use crate::holo_painter::{HoloMode, HoloPainter, HoloUniforms};
use crate::icons::{hare_active_pixels, hare_pearl_pixels};
use crate::palette::{
    CAPTION, CORAL, CORAL_SOFT, GOLD, GOLD_BORDER, GOLD_SOFT, OBSIDIAN_BG, OBSIDIAN_BORDER,
    OBSIDIAN_CARD, PEARL_TEXT, SLATE_MUTED, VIOLET, VIOLET_BORDER, VIOLET_SOFT,
};
use haste_core::auth::open_browser;
use haste_core::clipboard;
use haste_core::overlay::{PillState, TaskView};
use haste_core::session::SessionCommand;
use haste_core::storage::{ListeningStyle, PillConfig};
use rune::compose::{Compositor, Frame};
use rune::tok::type_;
use rune::{
    col, el, row, spacer, text, Align, Anim, Color, Cursor, Curve, Cx, Drag, Easing, El, KeyPolicy,
    Live, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, Phase,
    Pixels, ScreenEdge, Spring, Tx,
};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PILL_SURFACE: (f32, f32) = (520.0, 124.0);
pub const HOLO_EFFECT_MARK: u32 = 0x484F_4C4F;
const MAX_WIDTH: f32 = 472.0;
const CONFIRMATION: Duration = Duration::from_millis(850);
const RESULT: Duration = Duration::from_millis(2200);
const PROBLEM: Duration = Duration::from_secs(6);
const AUTO_HIDE: rune::WakeKey = rune::WakeKey::new(1);
const IDLE_SIZE: (f32, f32) = (136.0, 36.0);
const CHROME_SIZE: (f32, f32) = (170.0, 40.0);

#[derive(Clone)]
pub struct PillCallbacks {
    pub on_command: Arc<dyn Fn(SessionCommand) + Send + Sync>,
    pub preview: bool,
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_pin_changed: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_position: Arc<dyn Fn(f32, f32, Option<(i32, i32)>) + Send + Sync>,
}

impl Default for PillCallbacks {
    fn default() -> Self {
        Self {
            on_command: Arc::new(|_| {}),
            preview: false,
            on_open_settings: Arc::new(|| {}),
            on_pin_changed: Arc::new(|_| {}),
            on_position: Arc::new(|_, _, _| {}),
        }
    }
}

fn pointer_position() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: GetCursorPos writes one POINT and never moves the pointer.
        (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
    }
    #[cfg(target_os = "macos")]
    {
        haste_core::macos::pointer_position()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

fn display_at(displays: &[rune::Display], (x, y): (i32, i32)) -> Option<&rune::Display> {
    displays
        .iter()
        .find(|d| ((x - d.position.0) as u32) < d.size.0 && ((y - d.position.1) as u32) < d.size.1)
}

#[derive(Clone, Copy)]
struct Anchor {
    display: Option<(i32, i32)>,
    offset: (f32, f32),
}

impl Anchor {
    fn saved(config: &PillConfig) -> Option<Self> {
        Some(Self {
            display: config.custom_display,
            offset: (config.custom_x?, config.custom_y?),
        })
    }

    fn resolve(
        saved: Option<Self>,
        displays: &[rune::Display],
        pointer: Option<(i32, i32)>,
        preview: Option<usize>,
    ) -> Option<(&rune::Display, (f32, f32))> {
        let origin = saved.and_then(|a| a.display);
        let display = preview
            .and_then(|i| displays.get(i))
            .or_else(|| displays.iter().find(|d| Some(d.position) == origin))
            .or_else(|| pointer.and_then(|p| display_at(displays, p)))
            .or_else(|| displays.iter().find(|d| d.primary))
            .or_else(|| displays.first())?;
        // Never transplant the offset of a disconnected display.
        let offset = saved
            .filter(|a| a.display.is_none_or(|id| id == display.position))
            .map_or((0.0, 0.0), |a| a.offset);
        Some((display, offset))
    }
}

/// Display-local logical points. Rect placement uses the full display, so
/// account for taskbars on any edge before calculating the resting position.
#[derive(Clone, Copy)]
struct WorkArea {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    inset: f32,
    contain_host: bool,
    origin: (i32, i32),
    scale: f32,
}

impl WorkArea {
    fn for_overlay(
        handle: Option<&OverlayHandle<PillOverlayState>>,
        origin: Option<(i32, i32)>,
    ) -> Option<Self> {
        let displays = rune::displays();
        let display = Self::preferred(&displays, origin, crate::dev_display::index(&displays))?;
        Some(Self::select(handle, display))
    }

    fn preferred(
        displays: &[rune::Display],
        origin: Option<(i32, i32)>,
        dev: Option<usize>,
    ) -> Option<&rune::Display> {
        displays
            .iter()
            .find(|d| Some(d.position) == origin)
            .or_else(|| dev.and_then(|i| displays.get(i)))
            .or_else(|| displays.iter().find(|d| d.primary))
            .or_else(|| displays.first())
    }

    fn select(handle: Option<&OverlayHandle<PillOverlayState>>, display: &rune::Display) -> Self {
        if let Some(handle) = handle {
            handle.set_display(
                display
                    .id
                    .clone()
                    .map(rune::DisplayTarget::Id)
                    .unwrap_or(rune::DisplayTarget::Primary),
            );
        }
        let preview = std::env::var_os("HASTE_PREVIEW").is_some();
        let ((x, y), (width, height)) = display.work_area();
        let scale = display.scale as f32;
        Self {
            left: (x - display.position.0) as f32 / scale,
            top: (y - display.position.1) as f32 / scale,
            width: width as f32 / scale,
            height: height as f32 / scale,
            origin: display.position,
            scale,
            inset: if preview { 16.0 } else { 6.0 },
            contain_host: preview,
        }
    }

    fn offset_at(self, (x, y): (i32, i32), grip: [f32; 2]) -> (f32, f32) {
        (
            (x - self.origin.0) as f32 / self.scale - self.left - self.width * 0.5 - grip[0],
            (y - self.origin.1) as f32 / self.scale - self.top - self.height + PILL_SURFACE.1 * 0.5
                - grip[1],
        )
    }

    fn clamp(self, offset: (f32, f32), size: (f32, f32)) -> (f32, f32) {
        // Only the content needs to fit. The transparent host can straddle an edge.
        let dx = ((self.width - size.0) * 0.5 - self.inset).max(0.0);
        let dy = ((self.height - size.1) * 0.5 - self.inset).max(0.0);
        let middle = (PILL_SURFACE.1 - self.height) * 0.5;
        (
            offset.0.clamp(-dx, dx),
            offset.1.clamp(middle - dy, middle + dy),
        )
    }

    fn placement(self, offset: (f32, f32), height: f32) -> OverlayPlacement {
        OverlayPlacement::Rect {
            x: self.left + (self.width - PILL_SURFACE.0) * 0.5 + offset.0,
            y: self.top + self.height - PILL_SURFACE.1 + offset.1,
            width: PILL_SURFACE.0,
            height,
        }
    }
}

struct PillDrag {
    displays: Vec<rune::Display>,
    original: Option<WorkArea>,
    start: (f32, f32),
    grip: [f32; 2],
    moved: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Material {
    weights: [f32; 4],
    voice: f32,
    emphasis: f32,
}

impl Material {
    const REST: Self = Self {
        weights: HoloMode::Done.weights(),
        voice: 0.0,
        emphasis: 0.45,
    };

    // Retarget the material already on screen, even when a second change
    // interrupts a transition. Snap the tail so static states stop drawing.
    fn approach(&mut self, target: Self, dt: f32) {
        fn ease(value: &mut f32, goal: f32, decay: f32) {
            let remaining = (*value - goal) * decay;
            *value = if remaining.abs() < 0.001 {
                goal
            } else {
                goal + remaining
            };
        }
        let rate = if target.weights == HoloMode::Done.weights() {
            8.5
        } else {
            19.0
        };
        let decay = (-rate * dt).exp();
        for (value, goal) in self.weights.iter_mut().zip(target.weights) {
            ease(value, goal, decay);
        }
        ease(&mut self.emphasis, target.emphasis, decay);
        let voice_rate = if target.voice > self.voice { 34.0 } else { 8.0 };
        ease(&mut self.voice, target.voice, (-voice_rate * dt).exp());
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
    holographic: bool,
    pub(crate) listening: ListeningStyle,
    pub(crate) reduce_motion: bool,
    // Gradient noise is not periodic. Keep it separate from the wrapped foil clock.
    flow_time: f64,
    system_reduce_motion: bool,
    shown: bool,
    hide_armed: bool,
    motion: motion::Motion,
    outgoing: Option<PillState>,
    content_key: &'static str,
    anchor: Option<Anchor>,
    dragging: Option<PillDrag>,
    work_area: Option<WorkArea>,
    placed: Option<OverlayPlacement>,
    drawn: Live<[f32; 4]>,
    material: Material,
    tasks: Vec<TaskView>,
    outgoing_tasks: Vec<TaskView>,
    expanded: bool,
    #[cfg(windows)]
    dismiss_watch: Option<Arc<()>>,
}

impl PillOverlayState {
    pub fn new(pinned: bool, callbacks: PillCallbacks) -> Self {
        Self {
            state: PillState::Idle,
            pinned,
            voice_level: 0.0,
            phase: 0.0,
            width: IDLE_SIZE.0,
            height: IDLE_SIZE.1,
            drag_offset: (0.0, 0.0),
            auto_hide_at: None,
            hare_active: hare_active_pixels(),
            hare_pearl: hare_pearl_pixels(),
            callbacks,
            handle: None,
            holographic: true,
            listening: ListeningStyle::Holofilm,
            flow_time: 0.0,
            reduce_motion: false,
            system_reduce_motion: false,
            shown: false,
            hide_armed: false,
            motion: motion::Motion::new(),
            outgoing: None,
            content_key: "",
            anchor: None,
            dragging: None,
            work_area: None,
            placed: None,
            drawn: Live::new([0.0; 4]),
            material: Material::REST,
            tasks: Vec::new(),
            outgoing_tasks: Vec::new(),
            expanded: false,
            #[cfg(windows)]
            dismiss_watch: None,
        }
    }

    pub fn set_pill_state(&mut self, next: PillState) {
        // Sample the cursor's monitor on every new utterance when not dragged
        // during this session, even if the pill is pinned or showing a result.
        if self.shown
            && self.anchor.is_none()
            && self.tasks.is_empty()
            && !matches!(self.state, PillState::Listening { .. })
            && matches!(next, PillState::Listening { .. })
        {
            self.position_for_reveal();
        }
        // Keep its reading time, but never delay a new utterance or task.
        if matches!(next, PillState::Idle)
            && self.tasks.is_empty()
            && (self.auto_hide_at.is_some() || (self.expanded && self.problem().is_some()))
        {
            return;
        }
        if !matches!(next, PillState::Listening { .. }) {
            self.voice_level = 0.0;
        }
        let old = std::mem::replace(&mut self.state, next);
        if self.expanded && self.tasks.is_empty() && self.problem().is_none() {
            self.expand(false);
        }
        if self.is_visible() {
            self.outgoing = None;
        } else if self.shown && !matches!(old, PillState::Idle) {
            // Do not replace the final message with a frame of “Haste ready”.
            self.outgoing = Some(old);
        }
        self.reset_deadline();
        if self.drawer_mounted() {
            self.place();
        }
    }

    fn reset_deadline(&mut self) {
        let hold = match &self.state {
            _ if self.dragging.is_some() || self.expanded => None,
            PillState::Done { artifacts, .. } if quick_result(artifacts) => Some(CONFIRMATION),
            PillState::Cancelled => Some(CONFIRMATION),
            PillState::Done { .. } => Some(RESULT),
            PillState::Stuck { .. } | PillState::Limit { .. } | PillState::Error { .. } => {
                Some(PROBLEM)
            }
            _ => None,
        };
        self.auto_hide_at = hold.map(|duration| Instant::now() + duration);
    }

    fn problem(&self) -> Option<&str> {
        match self.display_state() {
            PillState::Error { message } => Some(message),
            PillState::Stuck { note } => Some(note),
            PillState::Limit { reason, .. } => Some(reason),
            _ => None,
        }
    }

    fn set_pinned(&mut self, pinned: bool) {
        self.pinned = pinned;
        self.sync_visibility();
    }

    pub(crate) fn sync_visibility(&mut self) {
        if self.is_visible() {
            self.outgoing = None;
            if !self.shown {
                self.position_for_reveal();
                self.shown = true;
                if let Some(handle) = &self.handle {
                    handle.show();
                }
            }
        }
    }

    fn position_for_reveal(&mut self) {
        if self.handle.is_none() || self.dragging.is_some() {
            return;
        }
        let displays = rune::displays();
        let preview = if self.callbacks.preview {
            crate::dev_display::index(&displays)
        } else {
            None
        };
        if let Some((display, offset)) =
            Anchor::resolve(self.anchor, &displays, pointer_position(), preview)
        {
            self.work_area = Some(WorkArea::select(self.handle.as_ref(), display));
            self.drag_offset = offset;
            self.place();
        }
    }

    fn painted(&self) -> bool {
        self.is_visible() || self.motion.pill.value.get() > 0.0
    }

    fn display_state(&self) -> &PillState {
        self.outgoing.as_ref().unwrap_or(&self.state)
    }

    // Change identity for a new kind of message, not for every partial word.
    fn message_key(&self) -> &'static str {
        match self.display_state() {
            PillState::Idle if !self.capsule_tasks().is_empty() => "task-status",
            PillState::Idle => "ready",
            PillState::Listening { .. } => "listening",
            PillState::Thinking => "thinking",
            PillState::ToolRunning { .. } => "tool",
            PillState::NeedsApproval { .. } => "review",
            PillState::Done { .. } => "done",
            PillState::Cancelled => "cancelled",
            PillState::Stuck { .. } => "stuck",
            PillState::Limit { .. } => "limit",
            PillState::Error { .. } => "error",
        }
    }

    pub fn is_visible(&self) -> bool {
        self.pinned
            || self.dragging.is_some()
            || !self.tasks.is_empty()
            || !matches!(self.state, PillState::Idle)
    }

    /// Width floor and height. Rune measures the actual label, icon and actions
    /// together, including proportional type, wide characters and font fallback.
    pub fn target_size(&self) -> (f32, f32) {
        match self.display_state() {
            PillState::Idle if self.drawer_mounted() || !self.capsule_tasks().is_empty() => {
                (194.0, 44.0)
            }
            PillState::Idle => IDLE_SIZE,
            PillState::Listening { .. } if self.listening != ListeningStyle::Transcript => {
                CHROME_SIZE
            }
            PillState::Listening { .. } => (138.0, 40.0),
            PillState::Thinking | PillState::ToolRunning { .. } => (194.0, 44.0),
            PillState::NeedsApproval { .. } if !self.capsule_tasks().is_empty() => (238.0, 44.0),
            PillState::NeedsApproval { .. } => (MAX_WIDTH, 82.0),
            PillState::Done { artifacts, .. } if quick_result(artifacts) => (104.0, 38.0),
            PillState::Done { .. } => (186.0, 44.0),
            PillState::Limit {
                manage_usage_url: Some(_),
                ..
            } => (414.0, 76.0),
            PillState::Cancelled => (128.0, 40.0),
            PillState::Stuck { .. } | PillState::Error { .. } | PillState::Limit { .. } => {
                (160.0, 44.0)
            }
        }
    }

    pub fn holo_mode(&self) -> HoloMode {
        match self.display_state() {
            PillState::Listening { .. } => HoloMode::Listening,
            PillState::Idle if !self.capsule_tasks().is_empty() => HoloMode::Working,
            PillState::Thinking | PillState::ToolRunning { .. } => HoloMode::Working,
            PillState::NeedsApproval { .. } => HoloMode::Approval,
            PillState::Done { .. } | PillState::Idle | PillState::Cancelled => HoloMode::Done,
            PillState::Stuck { .. } | PillState::Limit { .. } | PillState::Error { .. } => {
                HoloMode::Error
            }
        }
    }

    /// Prepare an already-settled snapshot before the first Rune layout.
    pub fn settle_geometry(&mut self) {
        self.motion.pill.settle(self.is_visible());
        self.motion.drawer.settle(self.expanded);
        self.motion.position(Some((0.0, 0.0)));
        (self.width, self.height) = self.target_size();
        self.material = self.target_material();
        self.drawn.set([
            (PILL_SURFACE.0 - self.width) * 0.5,
            (PILL_SURFACE.1 - self.height) * 0.5,
            self.width,
            self.height,
        ]);
    }

    fn uses_chrome(&self) -> bool {
        self.holographic
            && self.listening != ListeningStyle::Transcript
            && matches!(self.display_state(), PillState::Listening { .. })
    }

    fn target_material(&self) -> Material {
        if matches!(self.display_state(), PillState::Cancelled)
            || (matches!(self.display_state(), PillState::Idle) && self.capsule_tasks().is_empty())
        {
            return Material::REST;
        }
        let mode = self.holo_mode();
        let voice = if self.uses_chrome() {
            self.voice_level.clamp(0.0, 1.0)
        } else if mode == HoloMode::Listening && self.holographic && !self.reduce_motion {
            // Preserve the original transcript rim's response.
            let v = self.voice_level.clamp(0.0, 1.0);
            v * (2.0 - v)
        } else {
            0.0
        };
        Material {
            weights: mode.weights(),
            voice,
            emphasis: 1.0,
        }
    }

    pub(crate) fn advance(&mut self, dt: f32, reduced: bool) -> bool {
        let target = self.target_material();
        if self.uses_chrome() {
            // The lab's attack/release (0.055/0.024 per 110 samples at 22.05 kHz)
            // in seconds, independent of render cadence. Integrate the envelope
            // over the frame rather than scaling elapsed time by the latest level.
            let old = self.material.voice;
            let rate = if target.voice > old {
                11.339784
            } else {
                4.869581
            };
            let delta = (target.voice - old) * -(-rate * dt).exp_m1();
            let voice = old + delta;
            let settled = (target.voice - voice).abs() < 0.001;
            self.material = Material {
                voice: if settled { target.voice } else { voice },
                ..target
            };
            if self.reduce_motion || reduced {
                return !settled;
            }
            let energy = target.voice * dt - delta / rate;
            self.flow_time += 0.73 * (f64::from(dt) + 0.24 * f64::from(energy));
            return true;
        }
        if !self.painted() || !self.holographic || self.reduce_motion || reduced {
            self.material = Material {
                voice: 0.0,
                ..target
            };
            return false;
        }

        self.material.approach(target, dt);
        let [work, approval, done, error] = self.material.weights;
        let listening = (1.0 - work - approval - done - error).max(0.0);
        let speed = 1.08 * listening + 1.55 * self.material.voice + 2.78 * work + 0.82 * approval;
        self.phase = (self.phase + speed * dt) % TAU;
        speed > 0.0 || self.material != target
    }

    pub fn uniforms(&self, viewport: (f32, f32), scale: f32) -> HoloUniforms {
        let [x, y, w, h] = self.drawn.get();
        let (clock, response, finish) = if self.uses_chrome() {
            (
                self.flow_time as f32,
                1.0 + 0.055 * self.material.voice,
                2.0,
            )
        } else {
            (
                self.phase,
                self.material.voice,
                if self.holographic { 1.0 } else { 0.0 },
            )
        };
        HoloUniforms {
            size: [viewport.0, viewport.1, w, h],
            geom: [x + w * 0.5, y + h * 0.5, corner_radius(h), scale],
            anim: [
                clock,
                response,
                finish,
                if self.painted() {
                    self.material.emphasis
                } else {
                    0.0
                },
            ],
            weights: self.material.weights,
        }
    }

    fn clamped(&self, offset: (f32, f32)) -> (f32, f32) {
        self.clamped_for(offset, self.drawer_mounted())
    }

    fn clamped_for(&self, offset: (f32, f32), drawer: bool) -> (f32, f32) {
        let Some(area) = self.work_area else {
            return offset;
        };
        let mut adjusted = if drawer {
            // Lift the stack just enough to clear a taskbar. Never write the
            // temporary lift into the saved offset of the pill itself.
            let extra = self.panel_height() + tasks::GAP;
            let (x, y) = area.clamp(
                (offset.0, offset.1 + extra * 0.5),
                (MAX_WIDTH, self.target_size().1 + extra),
            );
            (x, y - extra * 0.5)
        } else {
            area.clamp(offset, (self.width, self.height))
        };
        if area.contain_host {
            // Keep the entire resting host on its chosen dev display.
            let dx = ((area.width - PILL_SURFACE.0) * 0.5).max(0.0);
            let top = PILL_SURFACE.1 - area.height;
            let height = if drawer {
                self.surface_size().1
            } else {
                PILL_SURFACE.1
            };
            let bottom = (PILL_SURFACE.1 - height).max(top);
            adjusted.0 = adjusted.0.clamp(-dx, dx);
            adjusted.1 = adjusted.1.clamp(top, bottom);
        }
        adjusted
    }

    fn place(&mut self) {
        let Some(handle) = &self.handle else { return };
        // Let the pointer carry the surface across a seam. Confining even
        // its transparent margins during the gesture pins it to one monitor.
        let offset = if self.dragging.is_some() {
            self.drag_offset
        } else {
            self.clamped(self.drag_offset)
        };
        let next = self
            .work_area
            .map(|area| area.placement(offset, self.surface_size().1));
        if next != self.placed {
            handle.set_placement(next);
            self.placed = next;
        }
    }

    fn layout(&mut self, [_, _, width, height]: [f32; 4], tx: &mut Tx) {
        self.width = width;
        self.height = height;
        if self.handle.is_some() && self.work_area.is_none() {
            self.position_for_reveal();
        }
        self.place();
        tx.live_only();
    }

    fn drag(&mut self, drag: &mut Drag, _tx: &mut Tx) {
        if drag.phase == Phase::Down {
            let displays = rune::displays();
            if let Some(display) = WorkArea::preferred(
                &displays,
                self.work_area.map(|a| a.origin),
                crate::dev_display::index(&displays),
            ) {
                self.work_area = Some(WorkArea::select(self.handle.as_ref(), display));
            }
            let start = self.drag_offset;
            let [px, py] = drag.window_point();
            self.dragging = Some(PillDrag {
                displays,
                original: self.work_area,
                start,
                moved: false,
                grip: [px - PILL_SURFACE.0 * 0.5, py - PILL_SURFACE.1 * 0.5],
            });
            self.auto_hide_at = None;
            return;
        }

        let Some(session) = &mut self.dragging else {
            return;
        };
        // A release can carry stale window-local coordinates after the host
        // moves. Commit the last delivered movement, including on capture loss.
        // Only an explicit Escape rolls the gesture back.
        if drag.escaped() {
            self.drag_offset = session.start;
            if let Some(display) = session
                .original
                .and_then(|area| session.displays.iter().find(|d| d.position == area.origin))
            {
                self.work_area = Some(WorkArea::select(self.handle.as_ref(), display));
            }
        } else if !drag.cancelled()
            && (drag.phase != Phase::Up || !session.moved)
            && (session.moved || drag.dx.abs().max(drag.dy.abs()) > 4.0)
        {
            if let Some(point) = drag.screen_point() {
                if let Some(display) = display_at(&session.displays, point) {
                    if self
                        .work_area
                        .is_none_or(|area| area.origin != display.position)
                    {
                        self.work_area = Some(WorkArea::select(self.handle.as_ref(), display));
                    }
                    if let Some(area) = self.work_area {
                        self.drag_offset = area.offset_at(point, session.grip);
                        session.moved = true;
                    }
                }
            } else {
                self.drag_offset = (session.start.0 + drag.dx, session.start.1 + drag.dy);
                session.moved = true;
            }
        }
        if drag.phase == Phase::Up {
            let moved = session.moved && !drag.escaped();
            self.dragging = None;
            self.reset_deadline();
            if moved {
                self.drag_offset = self.clamped_for(self.drag_offset, false);
                self.anchor = Some(Anchor {
                    offset: self.drag_offset,
                    display: self.work_area.map(|area| area.origin),
                });
                (self.callbacks.on_position)(
                    self.drag_offset.0,
                    self.drag_offset.1,
                    self.work_area.map(|a| a.origin),
                );
            } else if !drag.cancelled() && (!self.tasks.is_empty() || self.problem().is_some()) {
                self.expand(!self.expanded);
            }
        }
        self.place();
    }

    fn expire(&mut self, now: Instant) -> bool {
        if self.auto_hide_at.is_some_and(|deadline| now >= deadline) {
            self.auto_hide_at = None;
            self.set_pill_state(PillState::Idle);
            self.sync_visibility();
            return true;
        }
        false
    }

    fn step_motion(&mut self, clock: f64) -> bool {
        let visible = self.is_visible();
        let had_drawer = self.drawer_mounted();
        let lift = had_drawer.then(|| {
            if self.expanded && self.motion.drawer.value.get() == 1.0 {
                return (0.0, 0.0);
            }
            let rest = self.clamped_for(self.drag_offset, false);
            let stack = self.clamped(self.drag_offset);
            (rest.0 - stack.0, rest.1 - stack.1)
        });
        let running = self.motion.step(
            clock,
            visible,
            self.expanded,
            self.reduce_motion || self.system_reduce_motion,
        );
        let finished = !visible && self.motion.pill.value.get() == 0.0;
        if finished {
            self.motion.drawer.settle(false);
        }
        self.motion.position(lift);
        if had_drawer && !self.drawer_mounted() {
            self.place();
        }
        if finished {
            self.shown = false;
            self.anchor = None;
            self.outgoing = None;
            self.content_key = "";
            self.material = Material::REST;
            if let Some(handle) = &self.handle {
                handle.hide();
            }
        }
        if !self.drawer_mounted() && (visible || !self.shown) {
            self.outgoing_tasks.clear();
        }
        self.shown && running
    }

    fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        if !self.shown {
            return false;
        }
        let now = Instant::now();
        let mut changed = self.expire(now);
        if let Some(deadline) = self.auto_hide_at {
            tx.wake_after_key(AUTO_HIDE, deadline.saturating_duration_since(now));
            self.hide_armed = true;
        } else if self.hide_armed {
            tx.cancel_wake(AUTO_HIDE);
            self.hide_armed = false;
        }
        let key = self.message_key();
        if self.is_visible() && self.content_key != key {
            if !self.content_key.is_empty() {
                tx.animated();
                changed = true;
            }
            self.content_key = key;
        }
        let had_drawer = self.drawer_mounted();
        if self.step_motion(clock) {
            tx.wake_after(Duration::ZERO);
        }
        // Intermediate frames only update live paint and hit-test bindings.
        changed || !self.shown || had_drawer != self.drawer_mounted()
    }
}

/// A position save acknowledges a drag; it must not re-place the host. Only
/// startup or an explicit reset can replace the live gesture's anchor.
pub fn configure(
    handle: &OverlayHandle<PillOverlayState>,
    previous: Option<&PillConfig>,
    config: &PillConfig,
) {
    let saved = Anchor::saved(config);
    let reset = previous.is_some_and(|p| Anchor::saved(p).is_some() && saved.is_none());
    let initial = previous.is_none();
    let (pinned, holographic, reduce_motion) =
        (config.pinned, config.holographic, config.reduce_motion);
    let listening = config.listening;
    handle.update(move |s, _| {
        s.holographic = holographic;
        s.listening = listening;
        s.reduce_motion = reduce_motion;
        if initial || reset {
            s.anchor = None;
            if s.shown {
                s.position_for_reveal();
            }
        }
        s.set_pinned(pinned);
    });
}

fn corner_radius(height: f32) -> f32 {
    (height * 0.5).min(22.0)
}

fn action(
    key: &str,
    label: &str,
    colors: (Color, Color, Color),
    handler: impl Fn(&mut PillOverlayState, &mut Tx) + 'static,
) -> El {
    let (bg, fg, line) = colors;
    row()
        .key(key)
        .label(label)
        .h(26.0)
        .px(10.0)
        .center()
        .radius(13.0)
        .fill(bg)
        .border(1.0, line)
        .hover(PEARL_TEXT.alpha(0.09))
        .press(OBSIDIAN_BG.alpha(0.22))
        .cursor(Cursor::Pointer)
        .on_press(handler)
        .child(text(label).font(type_::LABEL).color(fg))
}

const NEUTRAL: (Color, Color, Color) = (OBSIDIAN_CARD, PEARL_TEXT, OBSIDIAN_BORDER);
const ACCENT: (Color, Color, Color) = (VIOLET_SOFT, VIOLET, VIOLET_BORDER);

fn pin(pinned: bool) -> El {
    action(
        "pill-pin",
        if pinned { "Auto-hide" } else { "Always show" },
        if pinned { ACCENT } else { NEUTRAL },
        |s, _| {
            s.set_pinned(!s.pinned);
            (s.callbacks.on_pin_changed)(s.pinned);
        },
    )
}

fn dot(color: Color) -> El {
    el().key("status-dot")
        .size(7.0, 7.0)
        .radius(3.5)
        .fill(color)
}

fn line() -> El {
    row().center_y().gap(10.0).pl(16.0).pr(10.0)
}

fn status(label: &str, color: Color) -> El {
    text(label)
        .key("status-label")
        .font(type_::BODY)
        .color(color)
        .truncate()
}

fn quick_result(artifacts: &haste_core::storage::DevArtifacts) -> bool {
    artifacts.report.model_calls == 0
        && artifacts.console_errors.is_empty()
        && artifacts.network_logs.is_empty()
        && artifacts.screenshots.is_empty()
        && artifacts.repro_steps.is_empty()
}

fn details() -> El {
    action("pill-details", "Details", NEUTRAL, |s, _| {
        s.expand(!s.expanded)
    })
}

fn alert(label: &str) -> El {
    line()
        .child(dot(CORAL))
        .child(status(label.lines().next().unwrap_or(label), PEARL_TEXT))
        .child(details())
}

fn listening(s: &PillOverlayState, locked: bool, partial: &str) -> El {
    let chrome = s.uses_chrome();
    // The same hare is ink on reflective metal and violet on the dark pill.
    let accent = if chrome { OBSIDIAN_BG } else { VIOLET };
    let mut content = line().px(17.0).child(
        el().key("hare")
            .size(18.0, 18.0)
            .pixels(&s.hare_active)
            .pixels_tint(accent),
    );
    if s.listening != ListeningStyle::Holofilm {
        let ink = if chrome { OBSIDIAN_BG } else { PEARL_TEXT };
        content = content.child(live_words(partial, ink));
    } else if chrome {
        content = content.child(spacer().key("space"));
    } else {
        content = content.child(status("Listening…", PEARL_TEXT));
    }
    if locked {
        content = content.child(dot(accent).key("lock-dot"));
    }
    content
}

fn live_words(partial: &str, ink: Color) -> El {
    let spoken = partial.trim();
    if spoken.is_empty() {
        status("Listening…", ink)
    } else {
        // An intrinsic-width, unwrapped child overflows to the left. Leading
        // padding keeps the first letter opaque until there really is overflow.
        row()
            .key("live-words-clip")
            .shrink()
            .center_y()
            .justify_end()
            .ml(-12.0)
            .clip_fade_x_edges(12.0, 0.0)
            .child(text(spoken).nowrap().pl(12.0).font(type_::BODY).color(ink))
    }
}

fn working(s: &PillOverlayState, label: &str) -> El {
    let content = line()
        .child(
            el().key("hare")
                .size(18.0, 18.0)
                .pixels(&s.hare_active)
                .pixels_tint(VIOLET),
        )
        .child(status(label, PEARL_TEXT))
        .child(spacer().key("space"));
    if let Some(task) = s.capsule_tasks().iter().find(|task| task.selected) {
        let id = task.id;
        content.child(action(
            &format!("pill-stop-{id}"),
            "Stop",
            tasks::STOP,
            move |s, _| (s.callbacks.on_command)(SessionCommand::StopTask(id)),
        ))
    } else if s.callbacks.preview {
        content.child(action("pill-stop", "Stop", tasks::STOP, |s, _| {
            (s.callbacks.on_command)(SessionCommand::Cancel)
        }))
    } else {
        content
    }
}

fn preview_approval(pending: &str) -> El {
    col()
        .px(17.0)
        .gap(8.0)
        .center()
        .child(
            row()
                .key("approval-question")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(dot(GOLD))
                .child(text("Approve?").font(type_::LABEL).color(GOLD))
                .child(
                    text(pending)
                        .font(type_::BODY)
                        .color(PEARL_TEXT)
                        .truncate_middle(),
                ),
        )
        .child(
            row()
                .key("approval-actions")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    text("Use your shortcut and say “yes” or “no”")
                        .font(CAPTION)
                        .color(SLATE_MUTED),
                )
                .child(spacer())
                .child(action("pill-deny", "Deny", NEUTRAL, |s, _| {
                    (s.callbacks.on_command)(SessionCommand::Approve(false))
                }))
                .child(action(
                    "pill-approve",
                    "Approve",
                    (GOLD_SOFT, GOLD, GOLD_BORDER),
                    |s, _| {
                        (s.callbacks.on_command)(SessionCommand::Approve(true));
                    },
                )),
        )
}

fn usage_limit(reason: &str) -> El {
    col()
        .px(17.0)
        .gap(6.0)
        .center()
        .child(
            row()
                .key("limit-reason")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(dot(CORAL))
                .child(status(reason, PEARL_TEXT)),
        )
        .child(
            row()
                .w_full()
                .key("limit-actions")
                .center_y()
                .gap(8.0)
                .child(text("ChatGPT plan").font(CAPTION).color(SLATE_MUTED))
                .child(spacer())
                .child(details())
                .child(action(
                    "pill-manage-usage",
                    "Manage usage",
                    ACCENT,
                    |s, _| {
                        if let PillState::Limit {
                            manage_usage_url: Some(url),
                            ..
                        } = &s.state
                        {
                            let _ = open_browser(url);
                        }
                    },
                )),
        )
}

pub fn pill_view(s: &PillOverlayState, cx: &mut Cx<PillOverlayState>) -> El {
    if s.reduce_motion {
        cx.reduced_motion(true);
    }
    let reduced = cx.is_reduced_motion();
    if !s.painted() || (reduced && !s.is_visible()) {
        return el().key("pill-hidden").w_full().h_full();
    }
    let tasks = s.capsule_tasks();
    let content = match s.display_state() {
        PillState::Idle if !tasks.is_empty() => {
            let label = tasks
                .iter()
                .find(|t| t.selected)
                .map_or("Tasks", |t| t.activity.as_str());
            line().child(dot(VIOLET)).child(status(label, PEARL_TEXT))
        }
        PillState::Idle => line()
            .child(el().key("hare").size(18.0, 18.0).pixels(&s.hare_pearl))
            .child(action("pill-settings", "Settings", NEUTRAL, |s, _| {
                (s.callbacks.on_open_settings)()
            }))
            .child(pin(s.pinned || !s.is_visible())),
        PillState::Listening { locked, partial } => listening(s, *locked, partial),
        PillState::Thinking => working(s, "Thinking…"),
        PillState::ToolRunning { activity, .. } => working(s, activity),
        PillState::NeedsApproval { action } if s.callbacks.preview && tasks.is_empty() => {
            preview_approval(action)
        }
        PillState::NeedsApproval { action } => line()
            .child(dot(GOLD))
            .child(text("Review").font(type_::LABEL).color(GOLD))
            .child(status(action, PEARL_TEXT)),
        PillState::Done { summary, artifacts } if quick_result(artifacts) => line()
            .px(16.0)
            .child(dot(VIOLET))
            .child(status(summary, PEARL_TEXT)),
        PillState::Done { summary, artifacts } => {
            let mut result = line().child(dot(VIOLET)).child(status(summary, PEARL_TEXT));
            if !artifacts.is_empty() {
                result = result.child(action("pill-copy", "Copy", ACCENT, |s, _| {
                    if let PillState::Done { summary, artifacts } = &s.state {
                        let _ = clipboard::copy_text(&artifacts.to_markdown("Haste run", summary));
                    }
                }));
            }
            result.child(pin(s.pinned))
        }
        PillState::Limit {
            reason,
            manage_usage_url: Some(_),
        } => usage_limit(reason),
        PillState::Limit { reason, .. } => alert(reason),
        PillState::Cancelled => line()
            .px(17.0)
            .child(dot(SLATE_MUTED))
            .child(status("Cancelled", SLATE_MUTED)),
        PillState::Stuck { note } => alert(&format!("Stuck: {note}")),
        PillState::Error { message } => alert(message),
    };

    let content = if tasks.is_empty() {
        content
    } else {
        row()
            .center_y()
            .pr(10.0)
            .child(content.min_w(0.0).shrink())
            .child(tasks::toggle(s))
    };
    let (min_width, height) = s.target_size();
    let radius = corner_radius(height);
    let content = content
        .key(s.message_key())
        .w_fit()
        .min_w(min_width)
        .max_w(MAX_WIDTH)
        .h(height)
        // Retire old glyphs before revealing the next message. The capsule
        // keeps its own continuous motion, even across rapid state changes.
        .transition_motion(Curve::tween(0.115, Easing::EASE_OUT), Anim::INSTANT);
    let mut capsule = row()
        .key("pill-drag-box")
        .w_fit()
        .h(height)
        .center()
        .motion(Spring::new(0.20, 0.0))
        .frame_motion(Curve::tween(0.20, Easing::cubic(0.22, 0.8, 0.32, 1.0)))
        .child(content)
        .clip_rounded(radius)
        .drawn_rect_into(&s.drawn)
        .on_layout_tx(PillOverlayState::layout)
        .cursor(if s.dragging.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Grab
        })
        .on_drag(PillOverlayState::drag);
    // Placement takes effect on a later host turn. Use the transform for the
    // actual surface, including the last tall frame before it shrinks.
    let tall = cx.window_size().1 > PILL_SURFACE.1 + 1.0;
    if !reduced {
        let offset = if tall {
            &s.motion.stack_offset
        } else {
            &s.motion.offset
        };
        capsule = capsule.live_offset(offset).live_scale(&s.motion.scale);
    }
    let capsule = rounded_hit(capsule, radius);
    let mut root = rune::effect(HOLO_EFFECT_MARK)
        .key("pill-root")
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .w_full()
        .h_full()
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), None)
                .h(PILL_SURFACE.1)
                .center()
                .child(capsule),
        );
    if s.handle.is_some() && !reduced {
        // Rune composites the effect, text and controls as one fading layer.
        root = root.live_opacity(&s.motion.pill.value);
    }
    if s.drawer_mounted() && (s.expanded || !reduced) && (tall || s.handle.is_none()) {
        root = root.child(tasks::panel(s, reduced));
    }
    if s.is_visible() {
        root
    } else {
        root.inert()
    }
}

const STRIPS: [(f32, f32); 4] = [(1.0, 0.0), (0.4, 0.2), (0.2, 0.4), (0.0, 1.0)];

fn rounded_hit(mut capsule: El, radius: f32) -> El {
    // Native input regions are rectangles. Inscribe overlapping strips so
    // neither the transparent corners nor the halo blocks the app behind it.
    for (dx, dy) in STRIPS {
        let x = Some(dx * radius);
        let y = Some(dy * radius);
        capsule = capsule.child(el().pin(x, y, x, y).hit());
    }
    capsule
}

#[derive(Default)]
pub struct HoloPillCompositor {
    painter: Option<(rune::compose::DeviceKey, HoloPainter)>,
    layer_painter: Option<HoloPainter>,
    animating: bool,
}

impl HoloPillCompositor {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Compositor<PillOverlayState> for HoloPillCompositor {
    fn animating(&self) -> bool {
        self.animating
    }

    fn release_gpu(&mut self) {
        self.painter = None;
        self.layer_painter = None;
    }

    fn render(&mut self, f: &mut Frame<'_, PillOverlayState>) {
        let key = f.device_key();
        let format = f.format;
        if self
            .painter
            .as_ref()
            .is_none_or(|(k, p)| *k != key || p.format != format)
        {
            self.painter = Some((key, HoloPainter::new(f.device, format)));
            let layer_format = f.ui.layer_format();
            self.layer_painter =
                (layer_format != format).then(|| HoloPainter::new(f.device, layer_format));
        }

        let scale = f.rt.window_scale();
        let logical = (f.size.0 as f32 / scale, f.size.1 as f32 / scale);
        let dt = (f.dt as f32).clamp(0.0, 0.05);
        let reduce = f.rt.reduced_motion();
        let system_reduce_motion = f.rt.system_reduced_motion();
        let s = &mut f.rt.state;
        s.system_reduce_motion = system_reduce_motion;
        self.animating = s.advance(dt, reduce);
        let uniforms = s.uniforms(logical, scale);
        let listening = matches!(s.state, PillState::Listening { .. })
            && (reduce || s.motion.pill.value.get() > 0.0);
        let queue = f.queue;
        f.prepare_ui();
        f.ui.draw_with(f.encoder, f.target, [0.0; 4], &mut |pass, site| {
            if site.mark == HOLO_EFFECT_MARK {
                // During a group fade Rune may use a different format and a
                // cropped or padded target. Keep both pipelines warm.
                let painter = if site.format == format {
                    &self.painter.as_ref().unwrap().1
                } else {
                    self.layer_painter.as_ref().unwrap()
                };
                let mut local = uniforms;
                if site.in_layer {
                    local.size[0] = site.size[0] as f32 / scale;
                    local.size[1] = site.size[1] as f32 / scale;
                    local.geom[0] -= site.origin[0] / scale;
                    local.geom[1] -= site.origin[1] / scale;
                }
                painter.write_uniforms(queue, &local);
                painter.draw_in_pass(pass);
                if listening {
                    haste_core::timing::listening_drawn();
                }
            }
        });
    }
}

pub fn install<S: 'static>(
    app: &mut rune::App<S>,
    callbacks: PillCallbacks,
    prewarm: bool,
) -> OverlayHandle<PillOverlayState> {
    let spec = OverlaySpec::new("haste-pill", PILL_SURFACE, pill_view)
        .edge(ScreenEdge::Bottom)
        .margin(0.0)
        .align(Align::Center)
        .options(OverlayOptions {
            input: OverlayInput::Regions,
            keys: KeyPolicy::None,
            prewarm,
            ..OverlayOptions::default()
        })
        .animate_reveal()
        .poll(PillOverlayState::poll)
        .srgb_blend(true)
        .compositor(HoloPillCompositor::new());

    let handle = app.overlay(spec, PillOverlayState::new(false, callbacks));
    let this = handle.clone();
    handle.update(move |s, _| {
        s.handle = Some(this);
    });
    handle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_text_and_rim_survive_the_hold_and_exit_until_the_last_frame() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Error {
            message: "Try again".into(),
        });
        s.sync_visibility();
        s.settle_geometry();
        let deadline = s.auto_hide_at.unwrap();
        s.set_pill_state(PillState::Idle);
        assert!(!s.expire(deadline - Duration::from_millis(1)));
        assert!(s.is_visible());
        assert!(s.expire(deadline));
        assert!(!s.is_visible() && s.shown);
        assert!(s.step_motion(4.0));
        assert_eq!(s.motion.pill.value.get(), 1.0);
        assert!(s.step_motion(4.07));
        assert!(matches!(s.display_state(), PillState::Error { .. }));
        assert_eq!(
            s.uniforms(PILL_SURFACE, 1.0).weights,
            HoloMode::Error.weights()
        );
        assert!(s.motion.pill.value.get() > 0.0 && s.motion.pill.value.get() < 1.0);
        assert!(!s.step_motion(4.17));
        assert!(!s.shown && !s.painted());
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).anim[3], 0.0);
    }

    #[test]
    fn renewed_speech_reverses_a_partial_exit_without_resetting_the_foil() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Thinking);
        s.sync_visibility();
        assert!(s.step_motion(1.0));
        assert!(s.step_motion(1.10));
        assert!(s.advance(0.05, false));
        s.set_pill_state(PillState::Idle);
        s.sync_visibility();
        assert!(s.step_motion(1.11));
        assert!(s.step_motion(1.15));
        let alpha = s.motion.pill.value.get();
        let offset = s.motion.offset.get();
        let weights = s.material.weights;
        s.set_pill_state(PillState::Listening {
            locked: false,
            partial: String::new(),
        });
        s.sync_visibility();
        assert!(s.step_motion(1.16));
        assert_eq!(s.motion.pill.value.get(), alpha);
        assert_eq!(s.motion.offset.get(), offset);
        assert_eq!(s.material.weights, weights);
        assert!(!s.step_motion(1.4));
        assert!(s.shown && s.outgoing.is_none());
        assert_eq!(s.motion.pill.value.get(), 1.0);
        assert_eq!(s.motion.offset.get(), [0.0; 2]);
    }

    #[test]
    fn pin_returns_to_idle_and_reduced_motion_lands_without_an_extra_frame() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.set_pill_state(PillState::Cancelled);
        s.sync_visibility();
        s.system_reduce_motion = true;
        assert!(!s.step_motion(0.0));
        assert_eq!(s.motion.pill.value.get(), 1.0);
        assert!(s.expire(s.auto_hide_at.unwrap()));
        assert!(!s.step_motion(4.0));
        assert!(matches!(s.display_state(), PillState::Idle));
        assert!(s.shown && s.is_visible());
        s.set_pinned(false);
        assert!(!s.step_motion(4.1));
        assert!(!s.shown && !s.painted());
    }

    #[test]
    fn speech_can_be_interrupted_without_a_jump_or_permanent_redraw() {
        let mut state = PillOverlayState::new(false, PillCallbacks::default());
        state.set_pill_state(PillState::Listening {
            locked: false,
            partial: String::new(),
        });
        state.voice_level = 0.9;
        state.settle_geometry();
        let peak = state.material.voice;
        state.set_pill_state(PillState::Thinking);
        assert!(state.advance(0.016, false));
        assert!(state.material.voice > 0.0 && state.material.voice < peak);
        state.set_pill_state(PillState::Done {
            summary: "Saved".into(),
            artifacts: Default::default(),
        });
        assert!(state.advance(0.016, false));
        assert!(state.material.weights[0] > 0.0);
        for _ in 0..90 {
            state.advance(0.016, false);
        }
        assert!(!state.advance(0.016, false));
        assert_eq!(state.material.weights, HoloMode::Done.weights());
        assert_eq!(state.material.voice, 0.0);
    }

    #[test]
    fn reduced_motion_freezes_flow_but_keeps_light_until_the_level_settles() {
        let mut state = PillOverlayState::new(false, PillCallbacks::default());
        state.set_pill_state(PillState::Listening {
            locked: true,
            partial: String::new(),
        });
        state.voice_level = 0.85;
        assert!(state.advance(0.016, false));
        let [time, light, ..] = state.uniforms(PILL_SURFACE, 1.0).anim;
        assert!(state.advance(0.016, true));
        let [still, brighter, ..] = state.uniforms(PILL_SURFACE, 1.0).anim;
        assert_eq!(still, time);
        assert!(brighter > light);
        state.reduce_motion = true;
        state.voice_level = 0.0;
        for _ in 0..120 {
            state.advance(0.016, false);
        }
        assert!(!state.advance(0.016, false));
        let [still, baseline, ..] = state.uniforms(PILL_SURFACE, 1.0).anim;
        assert_eq!((still, baseline), (time, 1.0));
        state.holographic = false;
        state.reduce_motion = false;
        assert!(!state.advance(0.016, false));
        assert!(!state.uses_chrome());
    }

    #[test]
    fn level_steps_only_change_light_and_future_flow_speed_even_past_a_full_turn() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Listening {
            locked: false,
            partial: String::new(),
        });
        s.settle_geometry();
        for _ in 0..200 {
            s.advance(0.05, false);
        }
        let silent = s.uniforms(PILL_SURFACE, 1.0);
        assert!((silent.anim[0] - 7.3).abs() < 1e-5);
        assert_eq!(silent.anim[1], 1.0);
        s.voice_level = 1.0;
        s.advance(0.0, false);
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).anim, silent.anim);
        s.advance(0.02, false);
        let onset = s.uniforms(PILL_SURFACE, 1.0);
        let step = onset.anim[0] - silent.anim[0];
        assert!(step > 0.73 * 0.02 && step < 0.73 * 1.24 * 0.02);
        assert!(onset.anim[1] > 1.0 && onset.anim[1] < 1.055);
        for _ in 0..50 {
            s.advance(0.02, false);
        }
        let peak = s.uniforms(PILL_SURFACE, 1.0);
        assert_eq!(peak.size, silent.size);
        assert_eq!(peak.geom, silent.geom);
        assert_eq!(peak.anim[1], 1.055);
        s.advance(0.02, false);
        let next = s.uniforms(PILL_SURFACE, 1.0);
        assert!((next.anim[0] - peak.anim[0] - 0.73 * 1.24 * 0.02).abs() < 1e-5);
    }

    #[test]
    fn drag_preserves_the_grab_point_between_negative_and_scaled_displays() {
        use haste_core::storage::Settings;
        let drag = PillDrag {
            displays: vec![
                rune::Display {
                    id: None,
                    name: None,
                    position: (0, 0),
                    size: (3840, 2160),
                    scale: 1.5,
                    primary: true,
                },
                rune::Display {
                    id: None,
                    name: None,
                    position: (-3440, 0),
                    size: (3440, 1440),
                    scale: 1.0,
                    primary: false,
                },
            ],
            grip: [-24.0, 8.0],
            original: None,
            start: (0.0, 0.0),
            moved: false,
        };
        for (point, origin) in [
            ((-1, 100), (-3440, 0)),
            ((0, 100), (0, 0)),
            ((960, 960), (0, 0)),
            ((-850, 800), (-3440, 0)),
        ] {
            let screen = display_at(&drag.displays, point).unwrap();
            assert_eq!(screen.position, origin);
            let area = WorkArea::select(None, screen);
            let offset = area.offset_at(point, drag.grip);
            let OverlayPlacement::Rect { x, y, .. } = area.placement(offset, PILL_SURFACE.1) else {
                panic!()
            };
            assert_eq!(
                origin.0 + ((x + PILL_SURFACE.0 * 0.5 + drag.grip[0]) * area.scale).round() as i32,
                point.0
            );
            assert_eq!(
                origin.1 + ((y + PILL_SURFACE.1 * 0.5 + drag.grip[1]) * area.scale).round() as i32,
                point.1
            );
        }
        assert!(display_at(&drag.displays, (-12, 1600)).is_none());
        let (left, offset) = Anchor::resolve(None, &drag.displays, Some((-20, 50)), None).unwrap();
        assert_eq!((left.position, offset), ((-3440, 0), (0.0, 0.0)));
        let mut settings = Settings::default();
        settings.pill.custom_x = Some(52.0);
        settings.pill.custom_y = Some(-67.0);
        settings.pill.custom_display = Some(left.position);
        settings.pill.pinned = true;
        let path = std::env::temp_dir().join(format!("haste-pill-{}.json", std::process::id()));
        settings.save_to(&path).unwrap();
        let restored = Settings::load_from(&path);
        std::fs::remove_file(path).unwrap();
        assert!(restored.pill.pinned);
        let saved = Anchor::saved(&restored.pill);
        let restore = |screens: &[rune::Display]| {
            let (screen, offset) = Anchor::resolve(saved, screens, Some((25, 600)), None).unwrap();
            (screen.position, offset)
        };
        assert_eq!(restore(&drag.displays), ((-3440, 0), (52.0, -67.0)));
        assert_eq!(restore(&drag.displays[..1]), ((0, 0), (0.0, 0.0)));
        let restored = WorkArea::preferred(&drag.displays, Some((0, 0)), Some(1)).unwrap();
        assert!(restored.primary);
        let unplugged = WorkArea::preferred(&drag.displays[0..1], Some((-3440, 0)), None).unwrap();
        assert!(unplugged.primary);
    }

    #[test]
    fn pin_click_and_drag_have_distinct_effects() {
        let (tx, positions) = std::sync::mpsc::channel();
        let callbacks = PillCallbacks {
            on_position: Arc::new(move |x, y, _| tx.send((x, y)).unwrap()),
            ..PillCallbacks::default()
        };
        let mut state = PillOverlayState::new(false, callbacks);
        state.set_pill_state(PillState::Done {
            summary: "Saved changes".into(),
            artifacts: haste_core::storage::DevArtifacts {
                console_errors: vec!["Bad response".into()],
                ..Default::default()
            },
        });
        let mut rt = rune::Runtime::with_text(
            state,
            pill_view,
            PILL_SURFACE,
            rune::Env {
                system_dark: true,
                scale: 1.5,
            },
            rune::text::TextSystem::new(rune_theme_opencode::FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("pill-pin");
        assert!(rt.state.pinned);
        let (x, y) = rt.find("status-dot").unwrap();
        // A moving native host ends the gesture at the original *local*
        // coordinates. Supply its desktop origin at both ends, at 150% DPI.
        let (x, y) = ((x / 2.0).round() * 2.0, (y / 2.0).round() * 2.0);
        let screen = rune::Display {
            id: None,
            name: None,
            position: (0, 0),
            size: (3840, 2160),
            scale: 1.5,
            primary: true,
        };
        let area = WorkArea::select(None, &screen);
        let OverlayPlacement::Rect {
            x: left, y: top, ..
        } = area.placement((0.0, 0.0), PILL_SURFACE.1)
        else {
            panic!()
        };
        let (px, py) = (
            (left * area.scale).round() as i32,
            (top * area.scale).round() as i32,
        );
        rt.set_window_pixels(Some((px, py)));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.state.work_area = Some(area);
        rt.state.dragging.as_mut().unwrap().displays = vec![screen];
        rt.pointer_move(x + 32.0, y - 18.0);
        rt.frame(1.0 / 60.0);
        assert!(positions.try_recv().is_err());
        rt.set_window_pixels(Some((px + 48, py - 27)));
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(positions.try_recv().unwrap(), (32.0, -18.0));
        assert_eq!(rt.state.anchor.unwrap().offset, (32.0, -18.0));
        assert!(rt.state.pinned);

        rt.set_window_pixels(None);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(x + 8.0, y - 10.0);
        rt.frame(1.0 / 60.0);
        rt.cancel_pointer();
        rt.frame(1.0 / 60.0);
        assert_eq!(positions.try_recv().unwrap(), (40.0, -28.0));
        assert_eq!(rt.state.drag_offset, (40.0, -28.0));
    }
}
