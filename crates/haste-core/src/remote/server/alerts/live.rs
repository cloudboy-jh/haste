//! A Live Activity is a lease on one uninterrupted task, not a permanent
//! subscription to a session. Keep its APNs token only in memory: a Mac restart
//! breaks continuity and must not silently attach to a later turn.
use super::{
    activity, now, reference, valid_token, Feed, Item, Monitor, Progress, Result, Server, Uuid,
    LIVE_VERSION,
};
use crate::remote::push::Phase;

const LIMIT: usize = 4;
const STALE: &str = "Live Activity ended. Review the latest task to track it again.";
const RENEW: u64 = 120;

fn progress(trust: &[u8; 32], machine: &str, item: &Item, plans: bool) -> Progress {
    let phase = match item.state.as_str() {
        "working" => Phase::Working,
        "waiting" => Phase::Waiting,
        "finished" => Phase::Finished,
        "failed" => Phase::Failed,
        "cancelled" => Phase::Cancelled,
        _ => return Progress::unavailable(),
    };
    let evidence = item.evidence.as_ref();
    Progress {
        phase,
        plan: plans && activity::is_plan(item),
        reference: Some(reference(trust, machine, item)),
        steps: evidence.map_or(0, |e| e.steps.len().min(4)),
        workers: item.workers.iter().filter(|w| w.state == "working").count(),
        passed: evidence.and_then(|e| e.passed),
        failed: evidence.and_then(|e| e.failed),
    }
}

pub(super) struct Watch {
    pub token: String,
    machine: String,
    work: String,
    updated_ms: u64,
    expires: u64,
    next: u64,
    last: u64,
    pub state: Progress,
}

impl Watch {
    fn new(
        trust: &[u8; 32],
        machine: &str,
        item: &Item,
        token: String,
        current: u64,
        plans: bool,
    ) -> Result<Self> {
        let state = progress(trust, machine, item, plans);
        if state.terminal() {
            return Err(STALE);
        }
        Ok(Self {
            token,
            machine: machine.into(),
            work: item.id.clone(),
            updated_ms: item.updated_ms,
            expires: current + 8 * 3600,
            next: current + RENEW,
            // The initial local ActivityKit content already has a timestamp.
            last: current,
            state,
        })
    }

    pub fn observe(&mut self, trust: &[u8; 32], feed: Option<&Feed>, current: u64, plans: bool) {
        // A terminal frame stays sealed even while an earlier HTTP request is
        // in flight. The same thread can already be working on another turn.
        if self.state.terminal() {
            return;
        }
        let item = feed
            .filter(|feed| feed.machine == self.machine)
            .and_then(|feed| feed.items.iter().find(|item| item.id == self.work))
            .filter(|item| item.updated_ms >= self.updated_ms);
        let state = match item {
            Some(item) => {
                self.updated_ms = item.updated_ms;
                progress(trust, &self.machine, item, plans)
            }
            None => Progress::unavailable(),
        };
        if state != self.state {
            // Coalesce progress churn; send transitions promptly. ActivityKit
            // discards out-of-order events using whole-second timestamps.
            let interval = if state.phase != self.state.phase || state.plan || self.state.plan {
                1
            } else {
                15
            };
            self.next = self.next.min(current.max(self.last + interval));
            self.state = state;
        }
    }

    pub fn due(&self) -> u64 {
        self.next.min(self.expires)
    }

    pub fn dispatch(&mut self, current: u64) {
        if current >= self.expires {
            self.state = Progress::unavailable();
        }
        self.last = current;
        self.next = current + RENEW;
    }
}

impl Monitor {
    fn cancel_delivery(&mut self, id: Uuid) {
        if self
            .sending
            .as_ref()
            .and_then(|d| d.live)
            .is_some_and(|(key, _)| key == id)
        {
            self.sending = None;
        }
    }

    // Dismissal or token invalidation can happen while iOS is suspended.
    pub(super) fn reconcile(&mut self, ids: &[String]) {
        self.live
            .retain(|id, _| ids.iter().any(|s| Uuid::parse_str(s).ok() == Some(*id)));
        if let Some((id, _)) = self.sending.as_ref().and_then(|d| d.live) {
            if !self.live.contains_key(&id) {
                self.sending = None;
            }
        }
    }
}

impl Server {
    pub(in crate::remote::server) fn work_live(
        &mut self,
        version: u32,
        id: &str,
        token: String,
        work: Option<String>,
        revision: Option<String>,
    ) -> Result<()> {
        if version != LIVE_VERSION || !self.activity_access() {
            return Err(activity::UNAVAILABLE);
        }
        let id = Uuid::parse_str(id).map_err(|_| STALE)?;
        let monitor = self.alerts.as_mut().ok_or("Turn on push alerts first.")?;
        if token.is_empty() {
            monitor.cancel_delivery(id);
            monitor.live.remove(&id);
            return Ok(());
        }
        if !valid_token(&token)
            || token == monitor.token
            || monitor
                .live
                .iter()
                .any(|(key, w)| *key != id && w.token == token)
        {
            return Err(STALE);
        }
        let current = now();
        match (work, revision) {
            (Some(work), Some(revision)) => {
                if monitor.live.len() >= LIMIT {
                    return Err("End another Live Activity before tracking this task.");
                }
                if monitor.live.contains_key(&id) || monitor.live.values().any(|w| w.work == work) {
                    return Err(STALE);
                }
                let watch = self.activity.as_ref().ok_or(STALE)?.current(
                    &work,
                    &revision,
                    |machine, item| {
                        Watch::new(
                            &monitor.tracker.trust,
                            machine,
                            item,
                            token,
                            current,
                            monitor.plans,
                        )
                    },
                )?;
                monitor.live.insert(id, watch);
            }
            (None, None) => {
                // A rotation can replace a token, never create a watch, move it
                // to different work, or extend the original eight-hour lease.
                let watch = monitor.live.get_mut(&id).ok_or(STALE)?;
                if current >= watch.expires || watch.state.terminal() {
                    return Err(STALE);
                }
                if watch.token != token {
                    watch.token = token;
                    watch.next = current.max(watch.last + 1);
                    monitor.cancel_delivery(id);
                }
            }
            _ => return Err(STALE),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::feed::Evidence;
    use crate::remote::server::tests::activity::feed;

    #[test]
    fn a_terminal_turn_cannot_be_replaced_in_the_delivery_queue() {
        let trust = [11; 32];
        let mut feed = feed();
        let mut watch = Watch::new(
            &trust,
            &feed.machine,
            &feed.items[0],
            "token".into(),
            100,
            false,
        )
        .unwrap();
        feed.items[0].state = "working".into();
        feed.items[0].revision = "r2".into();
        watch.observe(&trust, Some(&feed), 110, false);
        assert_eq!(watch.due(), 110);
        watch.dispatch(110);
        feed.items[0].revision = "r3".into();
        watch.observe(&trust, Some(&feed), 111, false);
        assert_eq!(watch.due(), 125);
        feed.items[0].state = "finished".into();
        feed.items[0].evidence = Some(Evidence {
            changes: None,
            steps: vec!["Private label".into(), "Other label".into()],
            passed: Some(7),
            failed: Some(0),
            artifact: Some("https://github.com/secret/repo/pull/8".into()),
            files: Vec::new(),
            more_files: false,
        });
        watch.observe(&trust, Some(&feed), 112, false);
        assert_eq!(watch.due(), 112);
        let expected = reference(&trust, &feed.machine, &feed.items[0]);
        feed.items[0].state = "working".into();
        feed.items[0].revision = "r4".into();
        watch.observe(&trust, Some(&feed), 113, false);
        assert_eq!(watch.state.phase, Phase::Finished);
        assert_eq!(watch.state.reference, Some(expected));
        assert_eq!(watch.state.steps, 2);
        assert_eq!(watch.state.passed, Some(7));
        let wire = serde_json::to_string(&watch.state).unwrap();
        for private in ["label", "secret", "question", "Test Mac", "r3", "token"] {
            assert!(!wire.contains(private));
        }
    }

    #[test]
    fn a_plan_loses_its_buttons_on_revocation_even_without_a_new_revision() {
        let trust = [1; 32];
        let mut feed = feed();
        let item = &mut feed.items[0];
        item.source = "Haste".into();
        item.detail = "Plan: private work".into();
        item.choices = vec!["No, cancel".into(), "Yes, run plan".into()];
        let mut watch = Watch::new(&trust, &feed.machine, item, "token".into(), 42, true).unwrap();
        assert!(watch.state.plan);
        let key = watch.state.reference.clone();
        watch.observe(&trust, Some(&feed), 42, false);
        assert!(!watch.state.plan);
        assert_eq!(watch.state.reference, key);
        assert_eq!(watch.due(), 43);
        assert!(!serde_json::to_string(&watch.state)
            .unwrap()
            .contains("private"));
        feed.items[0].choices = vec!["Deny".into(), "Approve".into()];
        watch.observe(&trust, Some(&feed), 44, true);
        assert!(!watch.state.plan);
    }

    #[test]
    fn missing_rewound_or_expired_work_ends_without_a_locator() {
        let trust = [3; 32];
        let feed = feed();
        let start = || {
            Watch::new(
                &trust,
                &feed.machine,
                &feed.items[0],
                "token".into(),
                50,
                false,
            )
            .unwrap()
        };
        let mut rewound = feed.clone();
        rewound.items[0].updated_ms -= 1;
        let mut other = feed.clone();
        other.machine.push('2');
        for next in [None, Some(&rewound), Some(&other)] {
            let mut watch = start();
            watch.observe(&trust, next, 51, false);
            assert_eq!(watch.state, Progress::unavailable());
        }
        let mut watch = start();
        watch.dispatch(50 + 8 * 3600);
        assert_eq!(watch.state, Progress::unavailable());
    }
}
