//! The frame poll drives presentation bindings, not a succession of layouts.
use rune::Live;

const ENTER: f64 = 0.20;
const EXIT: f64 = 0.155;
const UNFOLD: f64 = 0.46;
const ABSORB: f64 = 0.30;

pub(super) struct Reveal {
    pub value: Live<f32>,
    from: f32,
    target: f32,
    start: f64,
    duration: f64,
}

impl Reveal {
    fn closed() -> Self {
        Self {
            value: Live::new(0.0),
            from: 0.0,
            target: 0.0,
            start: 0.0,
            duration: 0.0,
        }
    }

    pub fn settle(&mut self, open: bool) {
        self.target = open as u8 as f32;
        self.value.set(self.target);
        self.duration = 0.0;
    }

    /// Retarget from the last frame, not from a hypothetical sample after a
    /// long idle. Short reversals cover less distance and land sooner.
    fn step(&mut self, now: f64, open: bool, reduced: bool, enter: f64) -> bool {
        self.transition(now, open, reduced, enter, EXIT)
    }

    fn transition(&mut self, now: f64, open: bool, reduced: bool, enter: f64, exit: f64) -> bool {
        let target = open as u8 as f32;
        if self.target != target {
            self.from = self.value.get();
            self.target = target;
            self.start = now;
            let distance = (target - self.from).abs() as f64;
            self.duration = (if open { enter } else { exit }) * distance.sqrt();
        }
        if self.duration == 0.0 {
            return false;
        }
        let t = (now - self.start) / self.duration;
        if reduced || t >= 1.0 {
            self.settle(open);
            return false;
        }
        // Ease out with zero velocity at both joins, including a reversal.
        let eased = (1.0 - (1.0 - t).powi(3) * (1.0 + 3.0 * t)) as f32;
        self.value.set(self.from + (target - self.from) * eased);
        true
    }
}

/// A single reversible clock for the chrome, shell, hare and matrix. Only a
/// direct handoff between the two shapes should play the transfer.
pub(crate) struct Mercury {
    pub width: Live<f32>,
    pub(super) hover: Reveal,
    widths: (f32, f32),
    pub activation: f32,
    target: Option<bool>,
    last: f64,
}

impl Mercury {
    pub(crate) fn new(idle: f32, listening: f32) -> Self {
        Self {
            width: Live::new(idle),
            widths: (idle, listening),
            hover: Reveal::closed(),
            activation: 0.0,
            target: None,
            last: 0.0,
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn set_widths(&mut self, idle: f32, listening: f32) {
        self.widths = (idle, listening);
    }

    pub(crate) fn highlight(&self) -> f32 {
        self.hover.value.get()
    }

    pub(crate) fn reveal(&self) -> f32 {
        smooth(0.100, 0.220, self.activation * 0.280)
    }

    pub fn step(&mut self, now: f64, target: Option<bool>, hover: bool, reduced: bool) -> bool {
        let hovering = self.hover.transition(now, hover, reduced, 0.14, 0.18);
        let Some(active) = target else {
            self.target = None;
            return hovering;
        };
        let goal = active as u8 as f32;
        if reduced || self.target.is_none() {
            self.activation = goal;
        } else if self.target == target && self.activation != goal {
            let step = ((now - self.last).max(0.0) / 0.280) as f32;
            self.activation += (goal - self.activation).clamp(-step, step);
        }
        self.target = target;
        self.last = now;
        let spread = smooth(0.060, 0.160, self.activation * 0.280);
        let (idle, listening) = self.widths;
        self.width.set(idle + (listening - idle) * spread);
        hovering || self.activation != goal
    }
}

pub(super) struct Motion {
    pub pill: Reveal,
    pub drawer: Reveal,
    pub matrix: Reveal,
    pub mercury: Mercury,
    pub scale: Live<f32>,
    pub offset: Live<[f32; 2]>,
    pub stack_offset: Live<[f32; 2]>,
    pub panel_offset: Live<[f32; 2]>,
    pub content: Live<f32>,
    pub extent: Live<f32>,
}

impl Motion {
    pub fn new() -> Self {
        Self {
            pill: Reveal::closed(),
            drawer: Reveal::closed(),
            matrix: Reveal::closed(),
            mercury: Mercury::new(super::IDLE_SIZE.0, super::MATRIX_SIZE.0),
            scale: Live::new(1.0),
            offset: Live::new([0.0; 2]),
            stack_offset: Live::new([0.0; 2]),
            panel_offset: Live::new([0.0; 2]),
            content: Live::new(0.0),
            extent: Live::new(0.0),
        }
    }

    pub fn step(
        &mut self,
        now: f64,
        visible: bool,
        expanded: bool,
        matrix: bool,
        reduced: bool,
    ) -> bool {
        let drawer = self.drawer.transition(now, expanded, reduced, UNFOLD, ABSORB);
        // On dismissal the anchor survives until the surface has returned to it.
        let pill = self.pill.step(now, visible || drawer, reduced, ENTER);
        let matrix = self.matrix.step(now, matrix, reduced, 0.09);
        pill || drawer || matrix
    }

    // The host takes the full stack's bounds once. Counter its lift inside
    // that surface until the drawer has unfolded, then undo it on the way out.
    pub fn position(&self, lift: Option<(f32, f32)>, direction: f32) {
        let hidden = 1.0 - self.pill.value.get();
        self.scale.set(1.0 - 0.055 * hidden);
        self.offset.set([0.0, 6.0 * hidden]);
        if let Some((dx, dy)) = lift {
            let progress = self.drawer.value.get();
            let folded = 1.0 - progress;
            let height = smooth(0.0, 0.93, progress);
            let opacity = smooth(0.80, 1.0, progress);
            let y = dy * folded + 6.0 * hidden;
            self.stack_offset.set([dx * folded, y]);
            self.panel_offset.set([0.0, y - direction * 5.0 * (1.0 - opacity)]);
            self.extent.set(height);
            self.content.set(opacity);
        }
    }
}

pub(super) fn smooth(start: f32, end: f32, value: f32) -> f32 {
    let t = ((value - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_polls_and_reversals_do_not_restart_or_jump() {
        let mut reveal = Reveal::closed();
        assert!(reveal.step(120.0, true, false, ENTER));
        assert_eq!(reveal.value.get(), 0.0);
        assert!(reveal.step(120.06, true, false, ENTER));
        let rising = reveal.value.get();
        assert!(rising > 0.0 && rising < 1.0);
        assert!(reveal.step(120.06, true, false, ENTER));
        assert_eq!(reveal.value.get(), rising);
        assert!(reveal.step(120.07, false, false, ENTER));
        assert_eq!(reveal.value.get(), rising);
        assert!(reveal.step(120.10, false, false, ENTER));
        let falling = reveal.value.get();
        assert!(falling > 0.0 && falling < rising);
        assert!(reveal.step(120.11, true, false, ENTER));
        assert_eq!(reveal.value.get(), falling);
        assert!(!reveal.step(120.32, true, false, ENTER));
        assert_eq!(reveal.value.get(), 1.0);
        assert!(!reveal.step(121.0, false, true, ENTER));
        assert_eq!(reveal.value.get(), 0.0);
    }
}
