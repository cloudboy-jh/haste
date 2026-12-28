//! Non-activating status pill. Rune owns the content, layout spring and input
//! regions. The shader follows the rectangle Rune actually drew this frame.

#[cfg(target_os = "macos")]
pub(crate) mod companion;
mod conversation;
#[cfg(target_os = "macos")]
mod dispatch;
mod glyph;
pub(crate) mod motion;
mod tasks;
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use tasks::watch_dismissal;

use crate::hare::{Playback, Pose, LEAP};
use crate::holo_painter::{HoloMode, HoloPainter, HoloUniforms};
use crate::palette::{self, PillColors, CAPTION};
use glyph::{glyph, icon_button, Glyph};
use haste_core::auth::open_browser;
use haste_core::clipboard;
use haste_core::overlay::{PillState, TaskView};
use haste_core::session::SessionCommand;
use haste_core::storage::{ListeningStyle, PillConfig, Theme};
use haste_core::voice::{VoiceLevel, VOICE_BANDS};
use rune::compose::{Compositor, Frame};
use rune::tok::{Family, TextStyle};
use rune::{
    col, el, row, spacer, text, Align, Anim, Color, Cursor, Curve, Cx, Drag, Easing, El, KeyPolicy,
    Live, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, Phase,
    ScreenEdge, Spring, Tx,
};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const FONTS: &[&[u8]] = &[
    rune_theme_opencode::FONTS[0],
    rune_theme_opencode::FONTS[1],
    rune_theme_opencode::FONTS[2],
    include_bytes!("../../../assets/fonts/geist/Geist.ttf"),
];

const fn geist(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named("Geist"))
}

const HEADING: TextStyle = geist(21.0, 600.0).tracking(-0.55).lh(28.0);
const SUBHEAD: TextStyle = geist(16.0, 550.0).tracking(-0.25).lh(21.0);
const BODY: TextStyle = geist(14.0, 400.0).lh(21.0);
const LABEL: TextStyle = geist(14.0, 500.0).tracking(-0.12).lh(19.0);
const SECONDARY: TextStyle = geist(12.0, 400.0).lh(16.0);

pub const PILL_SURFACE: (f32, f32) = (520.0, 124.0);
pub const HOLO_EFFECT_MARK: u32 = 0x484F_4C4F;
const MAX_WIDTH: f32 = 440.0;
const CAPSULE_MAX: f32 = 472.0;
const CONFIRMATION: Duration = Duration::from_millis(850);
const RESULT: Duration = Duration::from_millis(2200);
const REPLY: Duration = Duration::from_secs(3);
const PROBLEM: Duration = Duration::from_secs(6);
const AUTO_HIDE: rune::WakeKey = rune::WakeKey::new(1);
const IDLE_SIZE: (f32, f32) = (96.0, 38.0);
const MATRIX_SIZE: (f32, f32) = (210.0, 52.0);
const VOICE_WIDTH: f32 = 117.0;

type PermissionCallback = Arc<dyn Fn(&str) + Send + Sync>;
type PositionCallback = Arc<dyn Fn(f32, f32, Option<(i32, i32)>) + Send + Sync>;

#[derive(Clone)]
pub struct PillCallbacks {
    pub on_command: Arc<dyn Fn(SessionCommand) + Send + Sync>,
    pub preview: bool,
    pub on_request_permission: Option<PermissionCallback>,
    #[cfg(target_os = "macos")]
    pub on_open_activity: Arc<dyn Fn(Option<String>) + Send + Sync>,
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_pin_changed: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_position: PositionCallback,
}

impl Default for PillCallbacks {
    fn default() -> Self {
        Self {
            on_command: Arc::new(|_| {}),
            preview: false,
            on_request_permission: None,
            #[cfg(target_os = "macos")]
            on_open_activity: Arc::new(|_| {}),
            on_open_settings: Arc::new(|| {}),
            on_pin_changed: Arc::new(|_| {}),
            on_position: Arc::new(|_, _, _| {}),
        }
    }
}

pub(crate) fn pointer_position() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: GetCursorPos writes one POINT and never moves the pointer.
        (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
    }
    #[cfg(target_os = "macos")]
    {
        haste_core::platform::macos::pointer_position()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    None
}

pub(crate) fn display_at(displays: &[rune::Display], (x, y): (i32, i32)) -> Option<&rune::Display> {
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
    dock: Option<Dock>,
    #[cfg(target_os = "macos")]
    screen_height: f32,
    origin: (i32, i32),
    scale: f32,
}

#[derive(Clone, Copy)]
struct Dock {
    left: f32,
    right: f32,
    depth: f32,
}

#[cfg(target_os = "macos")]
impl Dock {
    fn bottom(area: WorkArea) -> Option<Self> {
        let work_bottom = area.top + area.height;
        let depth = area.screen_height - work_bottom;
        if depth < 2.0 {
            return None;
        }
        let (left, right, bottom) = haste_core::platform::macos::dock_tile_span()?;
        let x = area.origin.0 as f32 / area.scale;
        let y = area.origin.1 as f32 / area.scale;
        let bottom = bottom as f32 - y;
        if (left as f32) < x
            || right as f32 > x + area.width
            || bottom <= work_bottom
            || bottom > area.screen_height
        {
            return None;
        }
        // The Dock background extends beyond its outermost tiles.
        Some(Self {
            left: left as f32 - x - 12.0,
            right: right as f32 - x + 12.0,
            depth,
        })
    }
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
            #[cfg(target_os = "macos")]
            screen_height: display.size.1 as f32 / scale,
            dock: None,
        }
    }

    #[cfg(target_os = "macos")]
    fn for_drop(mut self, y: f32) -> Self {
        if y > 0.0 {
            self.dock = Dock::bottom(self);
        }
        self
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
        let x = offset.0.clamp(-dx, dx);
        let center = self.left + self.width * 0.5 + x;
        let radius = size.0 * 0.5 + self.inset;
        let extra = self
            .dock
            .filter(|dock| center + radius <= dock.left || center - radius >= dock.right)
            .map_or(0.0, |dock| dock.depth);
        (x, offset.1.clamp(middle - dy, middle + dy + extra))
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

#[derive(PartialEq)]
enum DragTarget {
    Body,
    Chevron,
}

struct PillDrag {
    voice_click: Option<bool>,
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

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    #[cfg(target_os = "macos")]
    Dispatch,
    Tasks,
    Reading,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permission {
    Accessibility,
    Microphone,
}

impl Permission {
    fn anchor(self) -> &'static str {
        match self {
            Self::Accessibility => "accessibility",
            Self::Microphone => "microphone",
        }
    }
}

pub struct PillOverlayState {
    pub state: PillState,
    pub pinned: bool,
    pub voice_level: VoiceLevel,
    bands: [f32; VOICE_BANDS],
    pub phase: f32,
    pub width: f32,
    pub height: f32,
    pub drag_offset: (f32, f32),
    pub auto_hide_at: Option<Instant>,
    hare_rect: Live<[f32; 4]>,
    pose: Pose,
    playback: Playback,
    pub callbacks: PillCallbacks,
    pub handle: Option<OverlayHandle<PillOverlayState>>,
    pub(crate) theme: Theme,
    pearl: std::cell::Cell<bool>,
    holographic: bool,
    pub(crate) listening: ListeningStyle,
    pub(crate) reduce_motion: bool,
    system_reduce_motion: bool,
    #[cfg(target_os = "macos")]
    companion: Option<rune::AppHandle<crate::settings::SettingsState>>,
    #[cfg(target_os = "macos")]
    revision: u64,
    #[cfg(target_os = "macos")]
    dispatch_task: Option<u64>,
    #[cfg(target_os = "macos")]
    activity_target: Option<String>,
    #[cfg(target_os = "macos")]
    outgoing_target: Option<String>,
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
    matrix_rect: Live<[f32; 4]>,
    material: Material,
    tasks: Vec<TaskView>,
    outgoing_tasks: Vec<TaskView>,
    permission: Option<Permission>,
    expanded: bool,
    panel: Panel,
    reading_height: f32,
    answer_copied: Option<bool>,
    hovered: bool,
    pointer_x: f32,
    #[cfg(any(windows, target_os = "macos"))]
    dismiss_watch: Option<Arc<()>>,
}

impl PillOverlayState {
    pub fn new(pinned: bool, callbacks: PillCallbacks) -> Self {
        Self {
            state: PillState::Idle,
            pinned,
            voice_level: VoiceLevel::default(),
            bands: [0.0; VOICE_BANDS],
            phase: 0.0,
            width: IDLE_SIZE.0,
            height: IDLE_SIZE.1,
            drag_offset: (0.0, 0.0),
            auto_hide_at: None,
            hare_rect: Live::new([0.0; 4]),
            pose: Pose::Idle,
            playback: Playback::default(),
            callbacks,
            handle: None,
            theme: Theme::System,
            pearl: std::cell::Cell::new(false),
            holographic: true,
            listening: ListeningStyle::default(),
            reduce_motion: false,
            system_reduce_motion: false,
            #[cfg(target_os = "macos")]
            companion: None,
            #[cfg(target_os = "macos")]
            revision: 0,
            #[cfg(target_os = "macos")]
            dispatch_task: None,
            #[cfg(target_os = "macos")]
            activity_target: None,
            #[cfg(target_os = "macos")]
            outgoing_target: None,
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
            matrix_rect: Live::new([0.0; 4]),
            material: Material::REST,
            tasks: Vec::new(),
            outgoing_tasks: Vec::new(),
            permission: None,
            expanded: false,
            panel: Panel::Tasks,
            reading_height: conversation::MAX_HEIGHT,
            answer_copied: None,
            hovered: false,
            pointer_x: 0.0,
            #[cfg(any(windows, target_os = "macos"))]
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
            self.voice_level = VoiceLevel::default();
        }
        let old = std::mem::replace(&mut self.state, next);
        self.answer_copied = None;
        #[cfg(target_os = "macos")]
        let dispatch = self.present_dispatch(&old);
        #[cfg(not(target_os = "macos"))]
        let dispatch = false;
        if dispatch {
            self.expand(true);
        } else if self.has_reading() {
            self.reading_height = conversation::MAX_HEIGHT;
            self.expand(true);
        } else if self.expanded && self.panel == Panel::Menu {
            if !self.idle_capsule() {
                self.expand(false);
            }
        } else if matches!(self.state, PillState::Listening { .. }) && self.expanded {
            self.expand(false);
        } else if matches!(self.state, PillState::NeedsApproval { .. })
            && !matches!(old, PillState::NeedsApproval { .. })
            && !self.tasks.is_empty()
        {
            self.set_panel(Panel::Tasks, true);
        } else if self.expanded && self.panel == Panel::Reading {
            // A new utterance or decision replaces the reader. Return directly
            // to any live controls, never a copy of an old task snapshot.
            if self.tasks.is_empty() {
                self.expand(false);
            } else {
                self.set_panel(Panel::Tasks, true);
            }
        } else if self.expanded && self.tasks.is_empty() && self.problem().is_none() {
            self.expand(false);
        }
        if self.is_visible() {
            self.outgoing = None;
        } else if self.shown && !matches!(old, PillState::Idle) {
            // Do not replace the final message with a frame of “Haste ready”.
            self.outgoing = Some(old);
        }
        self.pose = Pose::for_state(self.display_state());
        self.reset_deadline();
        #[cfg(target_os = "macos")]
        self.publish();
        if self.drawer_mounted() {
            self.place();
        }
    }

    fn reset_deadline(&mut self) {
        let hold = match &self.state {
            _ if self.dragging.is_some() => None,
            PillState::Reply { .. } => Some(REPLY),
            #[cfg(target_os = "macos")]
            PillState::Done { .. } if self.dispatch_open() => Some(Duration::from_secs(8)),
            _ if self.expanded => None,
            PillState::Done { artifacts, .. } if quick_result(artifacts) => {
                Some(if self.pose == Pose::Success {
                    LEAP
                } else {
                    CONFIRMATION
                })
            }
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
        if !pinned && self.expanded && self.panel == Panel::Menu {
            self.expand(false);
        }
        self.sync_visibility();
    }

    // A permission issue is an idle affordance, not a session result. Never
    // replace a task, interrupt a reader, or reset a message's expiry.
    pub(crate) fn set_permission(&mut self, permission: Option<Permission>) {
        if !self.callbacks.preview && self.permission != permission {
            self.permission = permission;
            self.sync_visibility();
        }
    }

    fn repair(&self) -> Option<Permission> {
        if matches!(self.display_state(), PillState::Idle) && self.capsule_tasks().is_empty() {
            self.permission
        } else {
            None
        }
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
            let area = WorkArea::select(self.handle.as_ref(), display);
            #[cfg(target_os = "macos")]
            let area = area.for_drop(offset.1);
            self.work_area = Some(area);
            self.drag_offset = offset;
            self.place();
        }
    }

    fn colors(&self) -> &'static PillColors {
        if self.pearl.get() {
            &palette::PEARL
        } else {
            &palette::OBSIDIAN
        }
    }

    fn painted(&self) -> bool {
        self.is_visible() || self.motion.pill.value.get() > 0.0
    }

    fn display_state(&self) -> &PillState {
        self.outgoing.as_ref().unwrap_or(&self.state)
    }

    fn idle_capsule(&self) -> bool {
        self.pinned && matches!(self.state, PillState::Idle) && self.tasks.is_empty()
    }

    fn live_words(&self) -> Option<&str> {
        // Never carry speech into the outgoing capsule on cancellation.
        match &self.state {
            PillState::Listening {
                command: false,
                partial,
                ..
            } if self.listening != ListeningStyle::Matrix && !partial.trim().is_empty() => {
                Some(partial.trim())
            }
            _ => None,
        }
    }

    fn mercury_target(&self) -> Option<bool> {
        if !self.capsule_tasks().is_empty() || self.compact_anchor() {
            return None;
        }
        match self.display_state() {
            PillState::Idle if self.permission.is_none() => Some(false),
            PillState::Listening { .. }
                if self.pinned && self.uses_matrix() && self.live_words().is_none() =>
            {
                Some(true)
            }
            _ => None,
        }
    }

    pub(crate) fn hover_at(&mut self, x: f32) {
        self.hovered = true;
        self.pointer_x = (2.0 * x / IDLE_SIZE.0 - 1.0).clamp(-1.0, 1.0);
    }

    fn step_mercury(&mut self, clock: f64, reduced: bool) -> bool {
        if !self.idle_capsule() {
            self.hovered = false;
        }
        let hover = self.hovered && !self.expanded && self.dragging.is_none();
        self.motion
            .mercury
            .step(clock, self.mercury_target(), hover, reduced)
    }

    // Change identity for a new kind of message, not for every partial word.
    fn message_key(&self) -> &'static str {
        match self.display_state() {
            PillState::Idle if !self.capsule_tasks().is_empty() => "task-status",
            PillState::Idle => self.permission.map_or("ready", Permission::anchor),
            PillState::Listening { .. } if self.live_words().is_some() => "dictating",
            PillState::Listening { .. } => "listening",
            PillState::Thinking if self.uses_matrix() => "listening",
            PillState::ToolRunning { .. } if self.retracting() => "listening",
            PillState::Thinking => "thinking",
            PillState::ToolRunning { .. } => "tool",
            PillState::NeedsApproval { .. } => "review",
            PillState::Reply { .. } => "reply",
            PillState::Answer { .. } => "answer",
            PillState::Discover => "discover",
            PillState::Done { .. } => "done",
            PillState::Cancelled => "cancelled",
            PillState::Stuck { .. } => "stuck",
            PillState::Limit { .. } => "limit",
            PillState::Error { .. } => "error",
        }
    }

    pub fn is_visible(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.companion.is_some() {
            return false;
        }
        self.pinned
            || self.permission.is_some()
            || self.dragging.is_some()
            || !self.tasks.is_empty()
            || !matches!(self.state, PillState::Idle)
    }

    /// Width floor and height. Rune measures the actual label, icon and actions
    /// together, including proportional type, wide characters and font fallback.
    pub fn target_size(&self) -> (f32, f32) {
        if self.dispatch_open() {
            return IDLE_SIZE;
        }
        if self.compact_anchor() {
            return (104.0, 44.0);
        }
        match self.display_state() {
            // Keep the task drawer's host height stable while removed rows fold away.
            PillState::Idle
                if self.permission.is_some()
                    || !self.capsule_tasks().is_empty()
                    || (self.panel == Panel::Tasks && self.drawer_mounted()) =>
            {
                (194.0, 44.0)
            }
            PillState::Idle => IDLE_SIZE,
            PillState::Listening { .. }
                if self.command_mode() || self.listening != ListeningStyle::Transcript =>
            {
                MATRIX_SIZE
            }
            PillState::Listening { .. } => (138.0, MATRIX_SIZE.1),
            PillState::Thinking if self.uses_matrix() => MATRIX_SIZE,
            PillState::ToolRunning { .. } if self.retracting() => MATRIX_SIZE,
            PillState::Thinking | PillState::ToolRunning { .. } => (194.0, 44.0),
            PillState::NeedsApproval { .. } => (194.0, 44.0),
            PillState::Reply { .. } => (104.0, 38.0),
            PillState::Answer { .. } | PillState::Discover => (104.0, 40.0),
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
            PillState::Idle if self.permission.is_some() => HoloMode::Error,
            PillState::Thinking | PillState::ToolRunning { .. } => HoloMode::Working,
            PillState::NeedsApproval { .. } => HoloMode::Approval,
            PillState::Reply { .. }
            | PillState::Answer { .. }
            | PillState::Discover
            | PillState::Done { .. }
            | PillState::Idle
            | PillState::Cancelled => HoloMode::Done,
            PillState::Stuck { .. } | PillState::Limit { .. } | PillState::Error { .. } => {
                HoloMode::Error
            }
        }
    }

    /// Prepare an already-settled snapshot before the first Rune layout.
    pub fn settle_geometry(&mut self) {
        self.motion.pill.settle(self.is_visible());
        self.motion.drawer.settle(self.expanded);
        self.motion.matrix.settle(self.uses_matrix());
        self.step_mercury(0.0, true);
        self.bands = self.voice_level.bands.map(|v| f32::from(v) / 255.0);
        self.motion.position(Some((0.0, 0.0)), self.direction());
        (self.width, self.height) = self.target_size();
        self.material = self.target_material();
        self.drawn.set([
            (PILL_SURFACE.0 - self.width) * 0.5,
            self.rise(self.surface_size().1) + (PILL_SURFACE.1 - self.height) * 0.5,
            self.width,
            self.height,
        ]);
    }

    fn dispatch_open(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.expanded && self.panel == Panel::Dispatch;
        #[cfg(not(target_os = "macos"))]
        false
    }

    fn compact_anchor(&self) -> bool {
        self.expanded
            && self.panel == Panel::Tasks
            && !matches!(
                self.display_state(),
                PillState::Listening { .. }
                    | PillState::Thinking
                    | PillState::Reply { .. }
                    | PillState::Answer { .. }
                    | PillState::Discover
            )
    }

    fn uses_matrix(&self) -> bool {
        !self.dispatch_open()
            && self.holographic
            && (self.command_mode() || self.listening != ListeningStyle::Transcript)
            && match self.display_state() {
                PillState::Listening { .. } => true,
                PillState::Thinking => !self.reduce_motion && !self.system_reduce_motion,
                _ => false,
            }
    }

    fn retracting(&self) -> bool {
        !self.dispatch_open()
            && matches!(self.display_state(), PillState::ToolRunning { .. })
            && self.motion.matrix.value.get() > 0.0
            && !self.reduce_motion
            && !self.system_reduce_motion
    }

    fn target_material(&self) -> Material {
        if matches!(
            self.display_state(),
            PillState::Cancelled
                | PillState::Reply { .. }
                | PillState::Answer { .. }
                | PillState::Discover
        ) || (matches!(self.display_state(), PillState::Idle)
            && self.capsule_tasks().is_empty()
            && self.permission.is_none())
        {
            return Material::REST;
        }
        let mode = self.holo_mode();
        let voice = if self.uses_matrix() {
            self.voice_level.amplitude.clamp(0.0, 1.0)
        } else if mode == HoloMode::Listening && self.holographic && !self.reduce_motion {
            // Preserve the original transcript rim's response.
            let v = self.voice_level.amplitude.clamp(0.0, 1.0);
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
        if self.uses_matrix() {
            self.material = target;
            let thinking = matches!(self.display_state(), PillState::Thinking);
            let still = self.reduce_motion || reduced;
            // Reach 90% of a new peak in 25 ms, release 90% in 160 ms.
            let attack = 10.0_f32.powf(-dt / 0.025);
            let decay = 10.0_f32.powf(-dt / 0.160);
            if thinking && !still {
                self.phase = (self.phase + 4.6 * dt) % TAU;
            }
            let mut peak = 0.0_f32;
            let mut changing = false;
            for (i, band) in self.bands.iter_mut().enumerate() {
                let goal = if thinking {
                    let angle = TAU * i as f32 / VOICE_BANDS as f32 - self.phase;
                    0.12 + 0.78 * (0.5 + 0.5 * angle.cos()).powi(6)
                } else {
                    f32::from(self.voice_level.bands[i]) / 255.0
                };
                let tail = (*band - goal) * if goal > *band { attack } else { decay };
                if tail.abs() < 0.002 {
                    *band = goal;
                } else {
                    *band = goal + tail;
                    changing = true;
                }
                peak = peak.max(*band);
            }
            self.material.voice = peak;
            if !thinking && !still {
                self.phase = (self.phase + peak * dt * 1.8) % TAU;
            }
            return changing || (!still && (thinking || peak > 0.0));
        }
        if !self.retracting() {
            self.bands.fill(0.0);
        }
        if self.mercury_target() == Some(false)
            || !self.painted()
            || !self.holographic
            || self.reduce_motion
            || reduced
        {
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

    // Grow out of the actual drawn capsule, even when Rune is still
    // interpolating its width or the host is moving in from a screen edge.
    fn liquid_panel(&self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let t = self.motion.drawer.value.get();
        let spread = motion::smooth(0.06, 0.82, t);
        let length = motion::smooth(0.0, 0.93, t);
        let base = neck_width(w);
        let width = base + (self.panel_width() - base) * spread;
        let height = self.panel_height() * length;
        let cx = x + w * 0.5;
        let from_edge = tasks::NECK * motion::smooth(0.0, 0.35, t) + height * 0.5;
        [
            cx + (PILL_SURFACE.0 * 0.5 - cx) * spread,
            y + h * 0.5 + self.direction() * (h * 0.5 + from_edge),
            width,
            height,
        ]
    }

    fn hare(&self, side: f32) -> El {
        el().key("hare")
            .size(side, side)
            .drawn_rect_into(&self.hare_rect)
    }

    pub(crate) fn hare_pose(&self) -> Pose {
        if !matches!(self.display_state(), PillState::Idle) {
            self.pose
        } else if self.repair().is_some() {
            Pose::Attention
        } else {
            Pose::Idle.with_tasks(self.capsule_tasks())
        }
    }

    pub fn uniforms(&self, viewport: (f32, f32), scale: f32) -> HoloUniforms {
        let [x, y, w, h] = self.drawn.get();
        let mut matrix = [0.0; 4];
        let mut bands = [0.0; 28];
        if self.command_mode() {
            bands[VOICE_BANDS] = 1.0;
        }
        let reduced = self.reduce_motion || self.system_reduce_motion;
        let transfer = &self.motion.mercury;
        let idle = self
            .mercury_target()
            .map_or(-1.0, |_| 1.0 - transfer.activation);
        let finish = if self.uses_matrix() || self.retracting() || (0.0..1.0).contains(&idle) {
            matrix = if idle >= 0.0 {
                [
                    24.0,
                    0.0,
                    VOICE_WIDTH / VOICE_BANDS as f32,
                    transfer.reveal(),
                ]
            } else {
                let [left, top, width, height] = self.matrix_rect.get();
                [
                    left - x + (width - w) * 0.5,
                    top - y + (height - h) * 0.5,
                    width / VOICE_BANDS as f32,
                    self.motion.matrix.value.get(),
                ]
            };
            if reduced {
                bands[..VOICE_BANDS].fill(self.material.voice);
                3.0
            } else {
                bands[..VOICE_BANDS].copy_from_slice(&self.bands);
                2.0
            }
        } else if self.holographic {
            1.0
        } else {
            0.0
        };
        let mut panel = [0.0; 4];
        let mut join = [0.0; 4];
        if self.motion.drawer.value.get() > 0.0 && viewport.1 > PILL_SURFACE.1 + 1.0 {
            panel = self.liquid_panel([x, y, w, h]);
            panel[0] -= x + w * 0.5;
            panel[1] -= y + h * 0.5;
            join = [
                self.motion.drawer.value.get(),
                self.direction(),
                tasks::RADIUS,
                neck_width(w),
            ];
        }
        let [left, top, width, height] = self.hare_rect.get();
        HoloUniforms {
            hare: if reduced {
                self.hare_pose().sample(0.0, true)
            } else {
                self.playback.frame()
            },
            slot: [
                left - x + (width - w) * 0.5,
                top - y + (height - h) * 0.5,
                width,
                f32::from(self.pearl.get()),
            ],
            panel,
            join,
            size: [viewport.0, viewport.1, w, h],
            geom: [x + w * 0.5, y + h * 0.5, corner_radius(h), scale],
            anim: [
                self.phase,
                self.material.voice,
                finish,
                if self.painted() {
                    self.material.emphasis
                } else {
                    0.0
                },
            ],
            weights: self.material.weights,
            mercury: [
                idle,
                transfer.highlight(),
                if reduced { 0.0 } else { self.pointer_x },
                self.direction(),
            ],
            matrix,
            bands,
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
            let extra = self.panel_height() + tasks::NECK;
            let shift = self.direction() * extra * 0.5;
            let (x, y) = area.clamp(
                (offset.0, offset.1 + shift),
                (self.panel_width(), self.target_size().1 + extra),
            );
            (x, y - shift)
        } else {
            area.clamp(offset, (self.width, self.height))
        };
        // Beside the Dock the transparent host may extend offscreen even in dev.
        if area.contain_host && !(area.dock.is_some() && adjusted.1 > 0.0) {
            // Keep the entire resting host on its chosen dev display.
            let dx = ((area.width - PILL_SURFACE.0) * 0.5).max(0.0);
            let height = if drawer {
                self.surface_size().1
            } else {
                PILL_SURFACE.1
            };
            let rise = self.rise(height);
            let top = PILL_SURFACE.1 - area.height + rise;
            let bottom = (PILL_SURFACE.1 - height + rise).max(top);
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
        let height = self.surface_size().1;
        let next = self
            .work_area
            .map(|area| area.placement((offset.0, offset.1 - self.rise(height)), height));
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

    fn command_mode(&self) -> bool {
        matches!(
            self.display_state(),
            PillState::Listening { command: true, .. }
        )
    }

    fn idle_controls(&self) -> bool {
        self.idle_capsule() && self.permission.is_none() && !self.expanded
    }

    // Remember the intended action at pointer-down. A recording ending under
    // the pointer must not turn a stop click into a new microphone request.
    fn voice_click(&self) -> Option<bool> {
        if self.idle_controls() {
            Some(true)
        } else if matches!(self.state, PillState::Listening { locked: true, .. }) {
            Some(false)
        } else {
            None
        }
    }

    fn drag(&mut self, drag: &mut Drag, target: DragTarget) {
        if drag.phase == Phase::Down {
            let displays = rune::displays();
            let original = self.work_area;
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
                voice_click: self.voice_click(),
                displays,
                original,
                start,
                moved: false,
                grip: [
                    px - PILL_SURFACE.0 * 0.5,
                    py - PILL_SURFACE.1 * 0.5 - self.rise(self.surface_size().1),
                ],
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
                WorkArea::select(self.handle.as_ref(), display);
                self.work_area = session.original;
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
            let voice = session.voice_click;
            if !moved && session.original.is_some() {
                self.work_area = session.original;
            }
            self.dragging = None;
            self.reset_deadline();
            if moved {
                #[cfg(target_os = "macos")]
                {
                    self.work_area = self.work_area.map(|area| area.for_drop(self.drag_offset.1));
                }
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
            } else if target == DragTarget::Body && !drag.cancelled() && !drag.escaped() {
                if let Some(start) = voice {
                    if self.voice_click() == Some(start) {
                        (self.callbacks.on_command)(if start {
                            SessionCommand::StartListening {
                                source: haste_core::trace::Source::Pill,
                            }
                        } else {
                            SessionCommand::StopListening
                        });
                    }
                } else if self.dispatch_open() {
                    #[cfg(target_os = "macos")]
                    self.open_dispatch();
                } else if (self.idle_capsule() && self.expanded)
                    || self.has_reading()
                    || !self.tasks.is_empty()
                    || self.problem().is_some()
                {
                    self.expand(!self.expanded);
                }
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
        let reduced = self.reduce_motion || self.system_reduce_motion;
        let mut running = self.motion.step(
            clock,
            visible,
            self.expanded,
            visible && self.uses_matrix(),
            reduced,
        );
        running |= self.step_mercury(clock, reduced);
        let finished = !visible && self.motion.pill.value.get() == 0.0;
        if finished {
            self.motion.drawer.settle(false);
            self.motion.matrix.settle(false);
            self.bands.fill(0.0);
        }
        self.motion.position(lift, self.direction());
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
        let had_drawer = self.drawer_mounted();
        let interactive = self.motion.content.get() > 0.0;
        if self.step_motion(clock) {
            tx.wake_after(Duration::ZERO);
        }
        // The floating host is non-activating: it never needs keyboard focus.
        self.playback.poll(
            self.hare_pose(),
            clock,
            self.shown && !self.reduce_motion && !self.system_reduce_motion,
            tx,
        );
        let key = self.message_key();
        if self.is_visible() && self.content_key != key {
            if !self.content_key.is_empty() {
                tx.animated();
                changed = true;
            }
            self.content_key = key;
        }
        // Intermediate frames only update live paint and hit-test bindings.
        changed
            || !self.shown
            || had_drawer != self.drawer_mounted()
            || interactive != (self.motion.content.get() > 0.0)
    }
}

/// A position save acknowledges a drag; it must not re-place the host. Only
/// startup or an explicit reset can replace the live gesture's anchor.
pub fn configure(
    handle: &OverlayHandle<PillOverlayState>,
    previous: Option<&PillConfig>,
    config: &PillConfig,
    theme: Theme,
) {
    let saved = Anchor::saved(config);
    let reset = previous.is_some_and(|p| Anchor::saved(p).is_some() && saved.is_none());
    let initial = previous.is_none();
    let (pinned, holographic, reduce_motion) =
        (config.pinned, config.holographic, config.reduce_motion);
    let listening = config.listening;
    handle.update(move |s, _| {
        s.theme = theme;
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

fn neck_width(width: f32) -> f32 {
    (width * 0.88).clamp(42.0, 112.0)
}

fn corner_radius(height: f32) -> f32 {
    (height * 0.5).min(26.0)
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
        .hover(fg.alpha(0.09))
        .press(fg.alpha(0.15))
        .cursor(Cursor::Pointer)
        .on_press(handler)
        .child(text(label).font(LABEL).color(fg))
}

fn pin(pinned: bool, c: &PillColors) -> El {
    action(
        "pill-pin",
        if pinned { "Auto-hide" } else { "Always show" },
        if pinned { c.accent } else { c.neutral },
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
        .font(BODY)
        .color(color)
        .truncate()
}

pub(crate) fn plan_label(yes: bool) -> &'static str {
    if yes {
        "Accept"
    } else {
        "Decline"
    }
}

pub(crate) fn decision_label(prompt: &str, yes: bool) -> &'static str {
    if prompt.starts_with("Plan: ") {
        plan_label(yes)
    } else if yes {
        "Approve"
    } else {
        "Deny"
    }
}

pub(crate) fn decision_icon(yes: bool, color: Color) -> El {
    glyph(if yes { Glyph::Check } else { Glyph::Close }, color)
}

fn quick_result(artifacts: &haste_core::storage::DevArtifacts) -> bool {
    artifacts.report.model_calls == 0
        && artifacts.console_errors.is_empty()
        && artifacts.network_logs.is_empty()
        && artifacts.screenshots.is_empty()
        && artifacts.repro_steps.is_empty()
}

fn details(c: &PillColors) -> El {
    action("pill-details", "Details", c.neutral, |s, _| {
        s.expand(!s.expanded)
    })
}

fn alert(s: &PillOverlayState, label: &str) -> El {
    let bar = line()
        .child(s.hare(22.0))
        .child(status(
            label.lines().next().unwrap_or(label),
            s.colors().text,
        ))
        .child(details(s.colors()));
    if matches!(s.display_state(), PillState::Error { .. }) {
        bar.child(icon_button(
            "dismiss-error",
            "Dismiss",
            Glyph::Close,
            s.colors().muted,
            |s, _| {
                s.expand(false);
                s.auto_hide_at = None;
                s.set_pill_state(PillState::Idle);
                s.sync_visibility();
                (s.callbacks.on_command)(SessionCommand::DismissError);
            },
        ))
    } else {
        bar
    }
}

fn permission_repair(s: &PillOverlayState, permission: Permission) -> El {
    let c = s.colors();
    let message = match permission {
        Permission::Accessibility => "Shortcuts off",
        Permission::Microphone => "Microphone access needed",
    };
    let mut row = line().child(s.hare(22.0)).child(status(message, c.text));
    if permission == Permission::Accessibility {
        row = row.child(action("pill-command", "Command", c.neutral, |s, _| {
            if s.repair() == Some(Permission::Accessibility) {
                (s.callbacks.on_command)(SessionCommand::StartListening {
                    source: haste_core::trace::Source::Pill,
                });
            }
        }));
    }
    row.child(action(
        "pill-permission",
        "Open Settings",
        c.accent,
        move |s, _| {
            // A new task or a grant can arrive between pointer down and up.
            if !s.callbacks.preview && s.repair() == Some(permission) {
                if let Some(request) = &s.callbacks.on_request_permission {
                    request(permission.anchor());
                }
            }
        },
    ))
}

fn listening(s: &PillOverlayState, locked: bool) -> El {
    let c = s.colors();
    let matrix = s.uses_matrix() || s.retracting();
    let speaking = matches!(s.display_state(), PillState::Listening { .. });
    let words = s.live_words();
    let mut content = line().gap(11.0).pl(21.0).pr(21.0).child(s.hare(40.0));
    if matrix {
        content = content.child(
            el().key("voice-matrix")
                .label(if s.command_mode() {
                    "Command"
                } else if speaking {
                    "Dictation"
                } else {
                    "Thinking"
                })
                .size(VOICE_WIDTH, 30.0)
                .drawn_rect_into(&s.matrix_rect),
        );
    }
    if let Some(spoken) = words {
        content = content.child(live_words(spoken, c.text));
    } else if !matrix {
        content = content.child(status(
            if s.command_mode() {
                "Command"
            } else {
                "Dictating…"
            },
            c.text,
        ));
    }
    if locked {
        content = content.child(dot(c.violet).key("lock-dot").pin(
            Some(55.0),
            Some(37.0),
            None,
            None,
        ));
    }
    content
}

fn live_words(spoken: &str, ink: Color) -> El {
    // Right-align overflow so corrections never push the newest word offscreen.
    // The matching inset keeps short phrases out of the fade.
    const FADE: f32 = 28.0;
    row()
        .key("live-words-clip")
        .shrink()
        .center_y()
        .justify_end()
        .clip_fade_x_edges(FADE, 0.0)
        .child(text(spoken).nowrap().pl(FADE).font(BODY).color(ink))
}

fn working(s: &PillOverlayState, label: &str) -> El {
    let content = line()
        .pl(10.0)
        .child(s.hare(24.0))
        .child(status(label, s.colors().text))
        .child(spacer().key("space"));
    with_stop(s, content)
}

fn with_stop(s: &PillOverlayState, content: El) -> El {
    if let Some(task) = s.capsule_tasks().iter().find(|task| task.selected) {
        #[cfg(target_os = "macos")]
        if task.stopping {
            return content;
        }
        let id = task.id;
        content.child(action(
            &format!("pill-stop-{id}"),
            "Stop",
            s.colors().stop,
            move |s, _| (s.callbacks.on_command)(SessionCommand::StopTask(id)),
        ))
    } else if s.callbacks.preview {
        content.child(action("pill-stop", "Stop", s.colors().stop, |s, _| {
            (s.callbacks.on_command)(SessionCommand::Cancel)
        }))
    } else {
        content
    }
}

fn usage_limit(s: &PillOverlayState, reason: &str) -> El {
    let c = s.colors();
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
                .child(s.hare(20.0))
                .child(status(reason, c.text)),
        )
        .child(
            row()
                .w_full()
                .key("limit-actions")
                .center_y()
                .gap(8.0)
                .child(text("ChatGPT plan").font(CAPTION).color(c.muted))
                .child(spacer())
                .child(details(c))
                .child(action(
                    "pill-manage-usage",
                    "Manage usage",
                    c.accent,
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
    // Resolve System on the same frame as the labels and the GPU shell.
    s.pearl.set(
        !crate::settings::controls::Paint::new(cx.env(), s.theme)
            .k
            .dark,
    );
    let c = s.colors();
    if s.reduce_motion {
        cx.reduced_motion(true);
    }
    let reduced = cx.is_reduced_motion();
    if !s.painted() || (reduced && !s.is_visible()) {
        return el().key("pill-hidden").w_full().h_full();
    }
    let tasks = s.capsule_tasks();
    let content = match s.display_state() {
        _ if s.dispatch_open() => row().center().label("Open in Activity").child(s.hare(33.0)),
        _ if s.compact_anchor() => {
            let mut anchor = line().gap(4.0).child(s.hare(18.0));
            if s.problem().is_some() {
                anchor = anchor
                    .child(glyph(Glyph::Alert, c.coral))
                    .child(icon_button(
                        "pill-details",
                        "Collapse",
                        Glyph::Collapse,
                        c.text,
                        |s, _| s.expand(false),
                    ));
            }
            anchor
        }
        PillState::Idle if !tasks.is_empty() => {
            let label = tasks
                .iter()
                .find(|t| t.selected)
                .map_or("Tasks", |t| t.activity.as_str());
            line().child(s.hare(22.0)).child(status(label, c.text))
        }
        PillState::Idle => match s.permission {
            Some(permission) => permission_repair(s, permission),
            None => row()
                .center()
                .label(app_label!(
                    "Click to give a command. Click the chevron or right-click for the ",
                    " menu."
                ))
                .child(el().key("hare").size(37.0, 37.0)),
        },
        PillState::Listening { locked, .. } if s.mercury_target().is_some() => {
            let mut voice = row().child(
                el().key("voice-matrix")
                    .label(if s.command_mode() {
                        "Command"
                    } else {
                        "Dictation"
                    })
                    .w_full()
                    .h_full(),
            );
            if *locked {
                voice = voice.child(dot(c.violet).key("lock-dot").pin(
                    Some(55.0),
                    Some(37.0),
                    None,
                    None,
                ));
            }
            voice
        }
        PillState::Listening { locked, .. } => listening(s, *locked),
        PillState::Thinking | PillState::ToolRunning { .. }
            if s.uses_matrix() || s.retracting() =>
        {
            with_stop(s, listening(s, false))
        }
        PillState::Thinking => working(s, "Thinking…"),
        PillState::Reply { text } => conversation::reply(s, text),
        PillState::Answer { text } => conversation::controls(s, Some(text)),
        PillState::Discover => conversation::controls(s, None),
        PillState::ToolRunning { activity, .. } => working(s, activity),
        PillState::NeedsApproval { action } => line()
            .child(s.hare(22.0))
            .child(text("Review").font(LABEL).color(c.gold))
            .child(status(action, c.text)),
        PillState::Done { summary, artifacts } if quick_result(artifacts) => line()
            .px(16.0)
            .child(s.hare(22.0))
            .child(status(summary, c.text)),
        PillState::Done { summary, artifacts } => {
            let mut result = line().child(s.hare(22.0)).child(status(summary, c.text));
            if !artifacts.is_empty() {
                result = result.child(action("pill-copy", "Copy", c.accent, |s, _| {
                    if let PillState::Done { summary, artifacts } = &s.state {
                        let _ = clipboard::copy_text(&artifacts.to_markdown("Haste run", summary));
                    }
                }));
            }
            result.child(pin(s.pinned, c))
        }
        PillState::Limit {
            reason,
            manage_usage_url: Some(_),
        } => usage_limit(s, reason),
        PillState::Limit { reason, .. } => alert(s, reason),
        PillState::Cancelled => line()
            .px(17.0)
            .child(s.hare(20.0))
            .child(status("Cancelled", c.muted)),
        PillState::Stuck { note } => alert(s, &format!("Stuck: {note}")),
        PillState::Error { message } => alert(s, message),
    };

    let content = if tasks.is_empty() || s.dispatch_open() {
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
    let content = if s.mercury_target().is_some() {
        // The shader paints the same hare throughout; don't crossfade two rows.
        content.key("mercury").live_width(&s.motion.mercury.width)
    } else {
        content
            .key(s.message_key())
            .w_fit()
            .min_w(min_width)
            .max_w(CAPSULE_MAX)
            .transition_motion(Curve::tween(0.115, Easing::EASE_OUT), Anim::INSTANT)
    }
    .h(height);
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
        .on_drag(|s: &mut PillOverlayState, drag, _| s.drag(drag, DragTarget::Body));
    if s.idle_controls() {
        // The shader draws the chevron 3–6 points from the menu-facing edge.
        // Give it the middle third of that edge. Sharing the drag handler lets
        // Rune cancel the button press when the gesture moves the pill.
        let above = s.above();
        let inset = Some(1.0 / 3.0);
        capsule = capsule.child(
            el().key("pill-chevron")
                .label(app_label!("", " menu"))
                .pin_frac(inset, above.then_some(0.0), inset, (!above).then_some(0.0))
                .h(12.0)
                .cursor(if s.dragging.is_some() {
                    Cursor::Grabbing
                } else {
                    Cursor::Pointer
                })
                .on_drag(|s: &mut PillOverlayState, drag, _| s.drag(drag, DragTarget::Chevron))
                .on_press(|s: &mut PillOverlayState| {
                    if s.idle_controls() {
                        s.expand(true);
                    }
                }),
        );
    }
    #[cfg(target_os = "macos")]
    if s.dispatch_open() && !tasks.is_empty() {
        capsule = capsule.on_secondary_press(|s: &mut PillOverlayState, _, _| {
            s.set_panel(Panel::Tasks, true);
        });
    }
    if s.idle_capsule() {
        capsule = capsule
            .on_secondary_press(|s: &mut PillOverlayState, _, _| {
                s.expand(!s.expanded);
            })
            .on_hover_change(|s: &mut PillOverlayState, inside, tx| {
                s.hovered = inside;
                tx.live_only();
                tx.request_poll();
            })
            .on_pointer_move_local(|s: &mut PillOverlayState, p, tx| {
                s.hover_at(p.x);
                tx.live_only();
            });
    }
    // Placement takes effect on a later host turn. Use the transform for the
    // actual surface, including the last tall frame before it shrinks.
    let tall = cx.window_size().1 > PILL_SURFACE.1 + 1.0;
    if !reduced && (tall || !s.uses_matrix()) {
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
            el().pin(Some(0.0), Some(s.rise(cx.window_size().1)), Some(0.0), None)
                .h(PILL_SURFACE.1)
                .center()
                .child(capsule),
        );
    if s.handle.is_some() && !reduced {
        // Rune composites the effect, text and controls as one fading layer.
        root = root.live_opacity(&s.motion.pill.value);
    }
    if s.drawer_mounted() && (s.expanded || !reduced) && (tall || s.handle.is_none()) {
        if s.expanded && (reduced || s.motion.content.get() > 0.0) {
            let throat = neck_width(s.target_size().0);
            let top = s.rise(cx.window_size().1)
                + PILL_SURFACE.1 * 0.5
                + s.direction() * (height + tasks::NECK) * 0.5;
            root = root.child(
                el().pin(
                    Some((PILL_SURFACE.0 - throat) * 0.5),
                    Some(top - tasks::NECK * 0.5),
                    None,
                    None,
                )
                .size(throat, tasks::NECK)
                .hit(),
            );
        }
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

    fn draw<S: 'static>(
        &mut self,
        f: &mut Frame<'_, S>,
        uniforms: HoloUniforms,
        clear: [f32; 4],
        listening: bool,
    ) {
        let key = f.device_key();
        let format = f.format;
        if self
            .painter
            .as_ref()
            .is_none_or(|(k, p)| *k != key || p.format != format)
        {
            let painter = HoloPainter::new(f.device, format);
            let layer_format = f.ui.layer_format();
            self.layer_painter = (layer_format != format).then(|| painter.for_layer(layer_format));
            self.painter = Some((key, painter));
        }

        let scale = uniforms.geom[3];
        let queue = f.queue;
        f.prepare_ui();
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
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

impl Compositor<crate::settings::SettingsState> for HoloPillCompositor {
    fn animating(&self) -> bool {
        self.animating
    }

    fn release_gpu(&mut self) {
        *self = Self::default();
    }

    fn render(&mut self, f: &mut Frame<'_, crate::settings::SettingsState>) {
        if !crate::settings::home::mounted(&f.rt.state) {
            self.animating = false;
            f.draw_ui();
            return;
        }
        let system = f.rt.system_reduced_motion();
        if f.rt.state.mercury.system_reduce_motion != system {
            f.rt.state.mercury.system_reduce_motion = system;
            f.request_redraw();
        }
        let reduced = f.rt.reduced_motion() || system || f.rt.state.settings.pill.reduce_motion;
        let mercury = &f.rt.state.mercury;
        let mut uniforms = mercury.uniforms(f.size, f.rt.window_scale(), reduced);
        uniforms.hare = if reduced {
            mercury.pose.with_tasks(&f.rt.state.tasks).sample(0.0, true)
        } else {
            mercury.playback.frame()
        };
        self.animating = !reduced && mercury.visible() && mercury.playback.animating();
        let listening = mercury.visible() && mercury.recording.is_some();
        let clear = f.rt.clear_color();
        self.draw(f, uniforms, clear, listening);
    }
}

impl Compositor<PillOverlayState> for HoloPillCompositor {
    fn animating(&self) -> bool {
        self.animating
    }

    fn release_gpu(&mut self) {
        *self = Self::default();
    }

    fn render(&mut self, f: &mut Frame<'_, PillOverlayState>) {
        let scale = f.rt.window_scale();
        let logical = (f.size.0 as f32 / scale, f.size.1 as f32 / scale);
        let dt = (f.dt as f32).clamp(0.0, 0.05);
        let reduce = f.rt.reduced_motion();
        let system_reduce_motion = f.rt.system_reduced_motion();
        if f.rt.state.system_reduce_motion != system_reduce_motion {
            f.rt.state.system_reduce_motion = system_reduce_motion;
            f.request_redraw();
        }
        let s = &mut f.rt.state;
        let material = s.advance(dt, reduce);
        let mut uniforms = s.uniforms(logical, scale);
        let still = reduce || s.reduce_motion || system_reduce_motion;
        if reduce && !s.reduce_motion && !system_reduce_motion {
            uniforms.hare = s.hare_pose().sample(0.0, true);
        }
        self.animating = s.shown && (material || (!still && s.playback.animating()));
        let listening = matches!(s.state, PillState::Listening { .. })
            && (reduce || s.motion.pill.value.get() > 0.0);
        self.draw(f, uniforms, [0.0; 4], listening);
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
    fn floating_pill_switches_theme_during_dictation_without_losing_the_transcript() {
        for system_dark in [true, false] {
            let mut s = PillOverlayState::new(true, PillCallbacks::default());
            s.listening = ListeningStyle::Both;
            s.set_pill_state(PillState::Listening {
                locked: false,
                command: false,
                partial: "Keep typing".into(),
            });
            s.settle_geometry();
            let mut rt = rune::Runtime::with_text(
                s,
                pill_view,
                PILL_SURFACE,
                rune::Env::new(system_dark, 1.0),
                rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
            );
            for (theme, light) in [
                (Theme::Light, true),
                (Theme::Dark, false),
                (Theme::System, !system_dark),
            ] {
                rt.update(move |s, _| s.theme = theme);
                rt.frame(0.0);
                let shell = rt.state.uniforms(PILL_SURFACE, 1.0);
                assert_eq!(shell.slot[3], f32::from(light));
                assert_eq!(rt.state.colors().text.r < 0.2, light);
                assert_eq!(rt.state.live_words(), Some("Keep typing"));
            }
        }
    }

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
            command: false,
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
    fn mercury_tracks_the_pointer_without_opening_or_keeping_idle_frames_alive() {
        let (send, commands) = std::sync::mpsc::channel();
        let mut s = PillOverlayState::new(
            true,
            PillCallbacks {
                on_command: Arc::new(move |cmd| send.send(cmd).unwrap()),
                ..Default::default()
            },
        );
        s.sync_visibility();
        s.settle_geometry();
        let mut rt = rune::Runtime::with_text(
            s,
            pill_view,
            PILL_SURFACE,
            rune::Env::new(true, 1.25),
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.poll = Some(PillOverlayState::poll);
        rt.frame(0.0);
        let (x, y) = rt.find("hare").unwrap();
        rt.pointer_move(x + 24.0, y);
        rt.frame(0.01);
        rt.frame(0.01);
        rt.frame(0.2);
        let hover = rt.state.uniforms(PILL_SURFACE, 1.25);
        assert_eq!(hover.mercury[1], 1.0);
        assert!((hover.mercury[2] - 0.5).abs() < 0.03);
        assert!(!rt.state.expanded && !rt.state.playback.animating());
        assert!(rt.next_wake().unwrap() > Duration::from_secs(7));
        rt.pointer_down(x, y);
        rt.pointer_move(x + 12.0, y);
        rt.pointer_up(x + 12.0, y);
        rt.frame(0.02);
        assert!(!rt.state.expanded && rt.state.anchor.is_some());
        let (x, y) = rt.find("hare").unwrap();
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.expanded && rt.state.panel == Panel::Menu);
        rt.click("hare");
        assert!(!rt.state.expanded && commands.try_recv().is_err());
        rt.click("hare");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StartListening {
                source: haste_core::trace::Source::Pill,
            })
        ));
        assert!(!rt.state.expanded);
        rt.state.set_pill_state(PillState::Listening {
            locked: true,
            command: false,
            partial: String::new(),
        });
        rt.frame(0.02);
        rt.click("pill-drag-box");
        assert!(matches!(
            commands.try_recv(),
            Ok(SessionCommand::StopListening)
        ));
    }

    #[test]
    fn only_a_completed_chevron_click_opens_the_menu_and_never_listens() {
        let (send, commands) = std::sync::mpsc::channel();
        let mut s = PillOverlayState::new(
            true,
            PillCallbacks {
                on_command: Arc::new(move |cmd| send.send(cmd).unwrap()),
                ..Default::default()
            },
        );
        s.settle_geometry();
        let mut rt = rune::Runtime::with_text(
            s,
            pill_view,
            PILL_SURFACE,
            rune::Env::new(true, 1.5),
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        let (x, y) = rt.find("pill-chevron").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.cancel_pointer();
        rt.frame(0.0);
        assert!(rt.state.anchor.is_none() && !rt.state.expanded);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 9.0, y);
        rt.pointer_up(x + 9.0, y);
        rt.frame(0.0);
        assert_eq!(rt.state.anchor.unwrap().offset, (9.0, 0.0));
        assert!(!rt.state.expanded);

        // A normal press spans frames; the hover animation retracts on down.
        rt.pointer_down(x, y);
        rt.frame(0.0);
        assert!(!rt.state.expanded);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.expanded && rt.state.panel == Panel::Menu);
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn mercury_hit_box_follows_the_shell_in_both_directions() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.sync_visibility();
        s.settle_geometry();
        let mut rt = rune::Runtime::with_text(
            s,
            pill_view,
            PILL_SURFACE,
            rune::Env::new(true, 1.5),
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.poll = Some(PillOverlayState::poll);
        rt.frame(0.0);
        for (state, start, end) in [
            (
                PillState::Listening {
                    locked: false,
                    command: false,
                    partial: String::new(),
                },
                96.0,
                MATRIX_SIZE.0,
            ),
            (PillState::Idle, MATRIX_SIZE.0, 96.0),
        ] {
            rt.update(|s, _| s.set_pill_state(state));
            rt.frame(0.0);
            for i in 0..=18 {
                let [left, _, width, _] = rt.state.drawn.get();
                let expected = rt.state.motion.mercury.width.get();
                assert!(
                    (width - expected).abs() <= 1.0,
                    "frame {i}: {width} vs {expected}"
                );
                assert!((left * 2.0 + width - PILL_SURFACE.0).abs() <= 1.0);
                if i == 0 {
                    assert_eq!(width, start);
                }
                rt.frame(1.0 / 60.0);
            }
            assert_eq!(rt.state.drawn.get()[2], end);
            if matches!(rt.state.state, PillState::Listening { .. }) {
                assert!(rt.next_wake().is_none() && rt.state.playback.animating());
            } else {
                assert!(rt.next_wake().unwrap() > Duration::from_secs(7));
                assert!(!rt.state.playback.animating());
            }
        }
    }

    #[test]
    fn idle_overlay_wakes_once_for_the_flick_and_sleeps_when_hidden_or_reduced() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.sync_visibility();
        s.settle_geometry();
        let mut rt = rune::Runtime::with_text(
            s,
            pill_view,
            PILL_SURFACE,
            rune::Env::default(),
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.poll = Some(PillOverlayState::poll);
        rt.window_focus(false);
        rt.frame(0.0);
        let due = rt.next_wake().unwrap().as_secs_f64();
        assert!((8.0..=15.0).contains(&due));
        assert!(!rt.state.playback.animating());
        rt.frame(due);
        assert!(rt.state.playback.animating());
        rt.frame(0.12);
        assert!(rt.state.playback.frame()[5] > 7.9);
        rt.frame(0.13);
        assert_eq!(rt.state.playback.frame(), [0.0; 8]);
        assert!(!rt.state.playback.animating());
        assert!(rt.next_wake().unwrap() >= Duration::from_secs(8));
        rt.set_live_visible(false);
        rt.frame(0.0);
        assert!(rt.next_wake().is_none() && !rt.state.playback.animating());
        rt.frame(60.0);
        rt.set_live_visible(true);
        rt.frame(0.0);
        assert!(rt.next_wake().unwrap() >= Duration::from_secs(8));
        rt.update(|s, _| s.reduce_motion = true);
        rt.frame(0.0);
        assert!(rt.next_wake().is_none() && !rt.state.playback.animating());
    }

    #[test]
    fn mercury_handoff_reverses_in_place_and_lands_without_a_render_loop() {
        let mut s = PillOverlayState::new(true, PillCallbacks::default());
        s.sync_visibility();
        s.settle_geometry();
        let listen = || PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        };
        s.set_pill_state(listen());
        s.voice_level = crate::preview::example_level(0.8);
        assert!(s.step_motion(10.0));
        s.advance(0.025, false);
        assert!(s.bands[11] > 0.7);
        assert!(s.step_motion(10.05));
        assert_eq!(s.motion.mercury.width.get(), 96.0);
        assert!(s.step_motion(10.13));
        let width = s.motion.mercury.width.get();
        let matrix = s.uniforms(PILL_SURFACE, 1.0).matrix;
        assert!(width > 96.0 && width < MATRIX_SIZE.0 && matrix[3] > 0.0 && matrix[3] < 1.0);
        s.set_pill_state(PillState::Idle);
        assert!(s.step_motion(10.14));
        assert_eq!(s.motion.mercury.width.get(), width);
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).matrix, matrix);
        assert!(s.step_motion(10.19));
        assert!(s.motion.mercury.width.get() < width);
        assert!(!s.step_motion(10.31));
        assert!(!s.advance(0.016, false));
        assert_eq!(s.motion.mercury.width.get(), 96.0);
        s.set_pill_state(listen());
        assert!(s.step_motion(10.32));
        assert!(!s.step_motion(10.601));
        assert_eq!(s.motion.mercury.width.get(), MATRIX_SIZE.0);
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).matrix[3], 1.0);
        s.reduce_motion = true;
        s.set_pill_state(PillState::Idle);
        assert!(!s.step_motion(10.61));
        assert_eq!(s.motion.mercury.width.get(), 96.0);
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
    fn speech_lights_its_band_quickly_then_decays_to_rest() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Listening {
            locked: false,
            command: false,
            partial: String::new(),
        });
        s.settle_geometry();
        assert!(!s.advance(0.016, false));
        let silent = s.uniforms(PILL_SURFACE, 1.0);
        s.voice_level.amplitude = 1.0;
        s.voice_level.bands[11] = 255;
        assert!(s.advance(0.025, false));
        assert!((s.bands[11] - 0.9).abs() < 0.01);
        assert!(s.bands[10] < s.bands[11]);
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).size, silent.size);
        s.voice_level = Default::default();
        s.advance(0.16, false);
        assert!((s.bands[11] - 0.09).abs() < 0.01);
        for _ in 0..20 {
            s.advance(0.05, false);
        }
        assert!(!s.advance(0.016, false));
        assert_eq!(s.uniforms(PILL_SURFACE, 1.0).bands, silent.bands);
    }

    #[test]
    fn reduced_motion_changes_only_the_centerline_brightness() {
        let mut s = PillOverlayState::new(false, PillCallbacks::default());
        s.set_pill_state(PillState::Listening {
            locked: true,
            command: false,
            partial: String::new(),
        });
        s.reduce_motion = true;
        s.settle_geometry();
        let silent = s.uniforms(PILL_SURFACE, 1.0);
        s.voice_level = crate::preview::example_level(0.85);
        s.advance(0.025, false);
        let lit = s.uniforms(PILL_SURFACE, 1.0);
        assert_eq!(lit.anim[0], silent.anim[0]);
        assert!(lit.bands[0] > silent.bands[0]);
        assert!(lit.bands[..27].iter().all(|&b| b == lit.bands[0]));
        s.set_pill_state(PillState::Thinking);
        assert!(!s.uses_matrix());
    }

    #[test]
    fn pill_can_rest_on_either_side_but_not_over_the_dock() {
        let area = WorkArea {
            left: 0.0,
            top: 32.0,
            width: 1440.0,
            height: 800.0,
            inset: 6.0,
            origin: (-2880, 0),
            scale: 2.0,
            contain_host: false,
            dock: Some(Dock {
                left: 320.0,
                right: 1120.0,
                depth: 68.0,
            }),
            #[cfg(target_os = "macos")]
            screen_height: 900.0,
        };
        for x in [220, 1220] {
            let offset = area.offset_at((-2880 + 2 * x, 1732), [0.0; 2]);
            assert_eq!(area.clamp(offset, IDLE_SIZE), offset);
            assert_eq!(area.clamp(offset, MATRIX_SIZE).1, 30.0);
            assert_eq!(area.clamp((offset.0, 200.0), IDLE_SIZE).1, 105.0);
            assert_eq!(area.clamp(offset, (300.0, 38.0)).1, 37.0);
        }
        assert_eq!(area.clamp((0.0, 100.0), IDLE_SIZE).1, 37.0);
        let plain = WorkArea { dock: None, ..area };
        assert_eq!(plain.clamp((500.0, 100.0), IDLE_SIZE).1, 37.0);
    }

    #[test]
    fn drag_preserves_the_grab_point_between_negative_and_scaled_displays() {
        use haste_core::storage::Settings;
        let drag = PillDrag {
            voice_click: None,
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
        state.expand(false);
        let mut rt = rune::Runtime::with_text(
            state,
            pill_view,
            PILL_SURFACE,
            rune::Env {
                system_dark: true,
                scale: 1.5,
            },
            rune::text::TextSystem::new(FONTS, rune_theme_opencode::FAMILIES),
        );
        rt.frame(0.0);
        rt.click("pill-pin");
        assert!(rt.state.pinned);
        let (x, y) = rt.find("hare").unwrap();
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
