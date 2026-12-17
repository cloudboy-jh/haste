//! The frame poll drives presentation bindings, not a succession of layouts.
use rune::Live;

const ENTER: f64 = 0.20;
const EXIT: f64 = 0.155;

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
    fn step(&mut self, now: f64, open: bool, reduced: bool) -> bool {
        let target = open as u8 as f32;
        if self.target != target {
            self.from = self.value.get();
            self.target = target;
            self.start = now;
            let distance = (target - self.from).abs() as f64;
            self.duration = (if open { ENTER } else { EXIT }) * distance.sqrt();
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

pub(super) struct Motion {
    pub pill: Reveal,
    pub drawer: Reveal,
    pub scale: Live<f32>,
    pub offset: Live<[f32; 2]>,
    pub stack_offset: Live<[f32; 2]>,
    pub panel_offset: Live<[f32; 2]>,
}

impl Motion {
    pub fn new() -> Self {
        Self {
            pill: Reveal::closed(),
            drawer: Reveal::closed(),
            scale: Live::new(1.0),
            offset: Live::new([0.0; 2]),
            stack_offset: Live::new([0.0; 2]),
            panel_offset: Live::new([0.0; 2]),
        }
    }

    pub fn step(&mut self, now: f64, visible: bool, expanded: bool, reduced: bool) -> bool {
        let pill = self.pill.step(now, visible, reduced);
        let drawer = self.drawer.step(now, expanded, reduced);
        pill || drawer
    }

    // The host takes the full stack's bounds once. Counter its lift inside
    // that surface until the drawer has unfolded, then undo it on the way out.
    pub fn position(&self, lift: Option<(f32, f32)>) {
        let hidden = 1.0 - self.pill.value.get();
        self.scale.set(1.0 - 0.055 * hidden);
        self.offset.set([0.0, 6.0 * hidden]);
        if let Some((dx, dy)) = lift {
            let folded = 1.0 - self.drawer.value.get();
            self.stack_offset
                .set([dx * folded, dy * folded + 6.0 * hidden]);
            self.panel_offset.set([0.0, dy * folded]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_polls_and_reversals_do_not_restart_or_jump() {
        let mut reveal = Reveal::closed();
        assert!(reveal.step(120.0, true, false));
        assert_eq!(reveal.value.get(), 0.0);
        assert!(reveal.step(120.06, true, false));
        let rising = reveal.value.get();
        assert!(rising > 0.0 && rising < 1.0);
        assert!(reveal.step(120.06, true, false));
        assert_eq!(reveal.value.get(), rising);
        assert!(reveal.step(120.07, false, false));
        assert_eq!(reveal.value.get(), rising);
        assert!(reveal.step(120.10, false, false));
        let falling = reveal.value.get();
        assert!(falling > 0.0 && falling < rising);
        assert!(reveal.step(120.11, true, false));
        assert_eq!(reveal.value.get(), falling);
        assert!(!reveal.step(120.32, true, false));
        assert_eq!(reveal.value.get(), 1.0);
        assert!(!reveal.step(121.0, false, true));
        assert_eq!(reveal.value.get(), 0.0);
    }
}
