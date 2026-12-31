//! Passive Windows pointing. Only the overlay receives hits; speech and actions never do.
use super::win::point;
use crate::storage::Settings;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetPhysicalCursorPos};

type Point = (i32, i32);
const DWELL: Duration = Duration::from_millis(180);
const RECHECK: Duration = Duration::from_millis(250);
const MAX_AGE: Duration = Duration::from_millis(500);

/// Physical desktop pixels, with exclusive right and bottom edges. No UI text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub point: Point,
    pub bounds: [i32; 4],
    pub app: String,
    pub role: String,
}

impl Target {
    fn contains(&self, (x, y): Point) -> bool {
        let [left, top, right, bottom] = self.bounds;
        (left..right).contains(&x) && (top..bottom).contains(&y)
    }
}

fn pointer() -> Option<Point> {
    let mut p = POINT::default();
    (unsafe { GetPhysicalCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

struct Hover {
    anchor: Point,
    due: Option<Instant>,
    visible: Option<Target>,
    expires: Instant,
}

impl Hover {
    fn parked(anchor: Point) -> Self {
        Self {
            anchor,
            due: None,
            visible: None,
            expires: Instant::now(),
        }
    }

    fn sample(&mut self, p: Point, now: Instant) {
        let distance = self.anchor.0.abs_diff(p.0).max(self.anchor.1.abs_diff(p.1));
        let threshold = if self.due.is_none() { 6 } else { 3 };
        if distance >= threshold {
            self.anchor = p;
            self.due = Some(now + DWELL);
        }
        if now >= self.expires || self.visible.as_ref().is_some_and(|t| !t.contains(p)) {
            self.visible = None;
        }
    }

    fn ready(&self, at: Instant) -> bool {
        self.due.is_some_and(|due| at >= due)
    }

    fn complete(&mut self, started: Instant, now: Instant, p: Point, hit: Option<Target>) -> bool {
        // A new dwell (even back at the same point) invalidates the last request.
        if !self.ready(started) {
            return false;
        }
        self.expires = started + MAX_AGE;
        let hit = hit.filter(|t| now < self.expires && t.contains(p));
        self.anchor = p;
        self.due = hit.as_ref().map(|_| now + RECHECK);
        let changed = self.visible != hit;
        self.visible = hit;
        changed
    }
}

fn config_for_hold<'a>(
    snapshot: &'a mut Option<Arc<Settings>>,
    settings: &RwLock<Settings>,
) -> Option<&'a Arc<Settings>> {
    let current = settings.try_read().ok()?;
    let config = snapshot.get_or_insert_with(|| Arc::new(current.clone()));
    (current.excluded_apps == config.excluded_apps && current.pill == config.pill).then_some(config)
}

/// Run a single UIA query at a time, including across releases. An unresponsive
/// provider must never hold up a hide, another voice command or the UI thread.
pub async fn track(
    mut held: watch::Receiver<bool>,
    settings: Arc<RwLock<Settings>>,
    mut draw: impl FnMut(Option<Target>, bool, bool),
) {
    let mut pending: Option<(Instant, JoinHandle<Option<Target>>)> = None;
    let mut hover: Option<Hover> = None;
    let mut snapshot = None;
    let mut tick = tokio::time::interval(Duration::from_millis(25));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            changed = held.changed() => {
                if hover.take().is_some_and(|h| h.visible.is_some()) {
                    draw(None, false, false);
                }
                if changed.is_err() {
                    return;
                }
                snapshot = None;
                if *held.borrow_and_update() {
                    hover = pointer().map(Hover::parked);
                }
                continue;
            }
            _ = tick.tick(), if hover.is_some() => {}
        }
        let state = hover.as_mut().unwrap();
        let shown = state.visible.is_some();
        let Some(p) = pointer() else {
            hover = None;
            if shown {
                draw(None, false, false);
            }
            continue;
        };
        let now = Instant::now();
        state.sample(p, now);
        if !shown && !state.ready(now) {
            continue;
        }
        let Some(config) = config_for_hold(&mut snapshot, &settings) else {
            hover = None;
            if shown {
                draw(None, false, false);
            }
            continue;
        };
        if pending.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (started, job) = pending.take().unwrap();
            let hit = job.await.ok().flatten();
            if state.complete(started, now, p, hit) && !held.has_changed().unwrap_or(true) {
                if let Some(target) = &state.visible {
                    let pill = &config.pill;
                    draw(Some(target.clone()), pill.holographic, pill.reduce_motion);
                }
            }
        }
        if shown && state.visible.is_none() {
            draw(None, false, false);
        }
        if pending.is_none() && state.ready(now) {
            let config = config.clone();
            let job = tokio::task::spawn_blocking(move || point::resolve(p, &config));
            pending = Some((now, job));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit() -> Option<Target> {
        Some(Target {
            point: (-20, 10),
            bounds: [-30, 10, -10, 20],
            app: "Explorer".into(),
            role: "Button".into(),
        })
    }

    #[test]
    fn parked_pointer_jitter_and_sweeps_do_not_pick() {
        let mut h = Hover::parked((0, 0));
        let now = Instant::now();
        h.sample((5, -4), now);
        assert!(!h.ready(now + DWELL));
        h.sample((6, 0), now);
        h.sample((12, 0), now + DWELL / 2);
        assert!(!h.ready(now + DWELL));
        h.sample((13, 1), now + DWELL);
        assert!(h.ready(now + DWELL * 2));
    }

    #[test]
    fn late_result_cannot_reappear_after_motion_or_another_hold() {
        let now = Instant::now();
        let mut h = Hover::parked((0, 0));
        let p = (-20, 10);
        h.sample(p, now);
        let started = now + DWELL;
        h.sample((0, 0), started);
        h.sample(p, started + DWELL / 2);
        assert!(!h.complete(started, started + DWELL * 2, p, hit()));
        let mut next = Hover::parked(p);
        assert!(!next.complete(started, started + DWELL, p, hit()));
        assert!(next.visible.is_none());
    }

    #[test]
    fn leaving_the_control_expiry_and_negative_rechecks_clear_the_outline() {
        let now = Instant::now();
        let p = (-20, 10);
        let started = now + DWELL;
        for (cursor, age) in [((-10, 10), RECHECK), ((-20, 20), RECHECK), (p, MAX_AGE)] {
            let mut h = Hover::parked((0, 0));
            h.sample(p, now);
            assert!(h.complete(started, started, p, hit()));
            h.sample(cursor, started + age);
            assert!(h.visible.is_none());
        }
        let mut h = Hover::parked((0, 0));
        h.sample(p, now);
        assert!(h.complete(started, started, p, hit()));
        let later = started + RECHECK;
        assert!(h.complete(later, later, p, None));
        assert!(h.visible.is_none());
        assert!(!h.ready(later + MAX_AGE));
    }
}
