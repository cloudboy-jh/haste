use super::*;
use crate::remote::server::{tests::activity::feed, Device};

#[test]
fn reference_matches_iphone_and_changes_with_permission_scope_and_revision() {
    let mut item = feed().items.remove(0);
    item.id = "work".into();
    let trust = Sha256::digest(b"paired").into();
    let original = reference(&trust, "mac", &item);
    assert_eq!(
        original,
        "2e30901b9e6ead1dc3fea73bfd88996a56a28571c7dad1b34a5a3e6a2189c8d5"
    );
    assert_ne!(original, reference(&[8; 32], "mac", &item));
    assert_ne!(original, reference(&trust, "other", &item));
    item.revision = "r2".into();
    assert_ne!(original, reference(&trust, "mac", &item));
}

#[test]
fn no_backlog_progress_or_duplicate_alerts_but_a_revised_question_is_new() {
    let store = Store::ephemeral();
    store.load().unwrap();
    let mut tracker = Tracker::new([1; 32], Watches::new());
    let mut work = feed();
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
    work.items[0].revision = "r2".into();
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
    work.items[0].revision = "r3".into();
    work.items[0].detail = "Use a new folder?".into();
    tracker.observe(&store, &work).unwrap();
    tracker.observe(&store, &work).unwrap();
    assert_eq!(tracker.queue.len(), 1);
    let notice = tracker.queue.front().unwrap();
    assert!(store.reserve_alert(&notice.reference).unwrap());
    assert!(!store.reserve_alert(&notice.reference).unwrap());
    work.items[0].action = None;
    for state in ["working", "working", "cancelled", "idle"] {
        work.items[0].state = state.into();
        work.items[0].revision.push('a');
        tracker.observe(&store, &work).unwrap();
        assert!(tracker.queue.is_empty());
    }
    for state in ["waiting", "failed", "finished"] {
        work.items[0].state = "working".into();
        tracker.observe(&store, &work).unwrap();
        work.items[0].state = state.into();
        tracker.observe(&store, &work).unwrap();
        assert_eq!(tracker.queue.len(), 1);
        assert_eq!(tracker.queue[0].id, "question");
    }
}

#[test]
fn a_fast_follow_up_notifies_once_without_a_working_snapshot() {
    let store = Store::ephemeral();
    store.load().unwrap();
    let mut tracker = Tracker::new([4; 32], Watches::new());
    let mut work = feed();
    work.items[1].state = "finished".into();
    tracker.observe(&store, &work).unwrap();
    tracker.followed("idle", "r1");
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
    work.items[1].revision = "r2".into();
    tracker.observe(&store, &work).unwrap();
    assert_eq!(
        tracker.queue.pop_front().unwrap().category,
        Category::FollowUp
    );
    tracker.observe(&store, &work).unwrap();
    tracker.followed("idle", "r1");
    work.items[1].revision = "r3".into();
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
}

#[test]
fn task_threads_survive_revisions_but_action_categories_respect_direct_access() {
    let store = Store::ephemeral();
    store.load().unwrap();
    let mut tracker = Tracker::new([4; 32], Watches::new());
    let mut feed = feed();
    feed.items[0].state = "working".into();
    tracker.observe(&store, &feed).unwrap();
    feed.items[0].state = "waiting".into();
    tracker.observe(&store, &feed).unwrap();
    let question = tracker.queue.pop_front().unwrap();
    assert!(matches!(
        question.payload(false, false),
        Payload::Alert {
            category: Category::Mac,
            ..
        }
    ));
    assert!(matches!(
        question.payload(true, false),
        Payload::Alert {
            category: Category::Question,
            ..
        }
    ));
    feed.items[0].state = "finished".into();
    feed.items[0].revision = "new".into();
    feed.items[0].action = Some("follow_up".into());
    feed.items[0].choices.clear();
    tracker.observe(&store, &feed).unwrap();
    let finished = tracker.queue.pop_front().unwrap();
    assert_eq!(question.group, finished.group);
    assert_ne!(question.reference, finished.reference);
    assert!(matches!(
        finished.payload(false, false),
        Payload::Alert {
            category: Category::Finished,
            ..
        }
    ));
    assert!(matches!(
        finished.payload(true, false),
        Payload::Alert {
            category: Category::FollowUp,
            ..
        }
    ));
    feed.items[1].state = "failed".into();
    tracker.observe(&store, &feed).unwrap();
    assert_ne!(tracker.queue[0].group, finished.group);
}

#[test]
fn only_a_confirmed_haste_plan_with_live_grants_offers_decision_actions() {
    let store = Store::ephemeral();
    store.load().unwrap();
    let mut tracker = Tracker::new([7; 32], Watches::new());
    let mut feed = feed();
    feed.items[0].source = "Haste".into();
    feed.items[0].state = "working".into();
    tracker.observe(&store, &feed).unwrap();
    feed.items[0].state = "waiting".into();
    feed.items[0].detail = "Plan: private work".into();
    feed.items[0].choices = vec!["No, cancel".into(), "Yes, run plan".into()];
    tracker.observe(&store, &feed).unwrap();
    let notice = tracker.queue.pop_front().unwrap();
    for (direct, plans, expected) in [
        (true, true, Category::Plan),
        (true, false, Category::Mac),
        (false, true, Category::Mac),
    ] {
        let Payload::Alert { category, .. } = notice.payload(direct, plans) else {
            panic!("expected task alert");
        };
        assert_eq!(category, expected);
    }
    feed.items[0].revision = "next-plan".into();
    tracker.observe(&store, &feed).unwrap();
    let replacement = tracker.queue.pop_front().unwrap();
    assert_eq!(replacement.group, notice.group);
    assert_ne!(replacement.reference, notice.reference);
    assert_eq!(replacement.category, Category::Plan);
    for choices in [["Deny", "Approve"], ["Apply", "Skip"]] {
        feed.items[0].choices = choices.map(String::from).into();
        tracker.observe(&store, &feed).unwrap();
        assert_eq!(tracker.queue.pop_front().unwrap().category, Category::Mac);
    }
}

#[tokio::test]
async fn live_registration_requires_a_current_view_and_rotation_never_rebinds_a_task() {
    use crate::remote::bridge::Desktop;
    let (desktop, _) = Desktop::test();
    let mut server = Server::new(Store::ephemeral(), desktop).unwrap();
    server.status.enabled = true;
    server.status.device = Some(Device {
        activity: true,
        ..Device::default()
    });
    let (source, updates) = tokio::sync::watch::channel(Some(Ok(feed())));
    server.alerts = Some(Monitor {
        updates: updates.clone(),
        token: "ab".repeat(32),
        tracker: Tracker::new([9; 32], Watches::new()),
        live: HashMap::new(),
        direct: false,
        plans: false,
        provider: crate::remote::push::tests::provider(),
        sending: None,
    });
    let nonce = Uuid::from_u128(5);
    let id = nonce.to_string();
    let start = |server: &mut Server| {
        server.work_live(
            LIVE_VERSION,
            &id,
            "cd".repeat(48),
            Some("question".into()),
            Some("r1".into()),
        )
    };
    assert!(start(&mut server).is_err());
    server.activity = Some(activity::Subscription::new(updates, false));
    assert!(start(&mut server).is_err());
    server
        .activity
        .as_mut()
        .unwrap()
        .snapshot(false, false)
        .unwrap();
    assert!(server
        .work_live(LIVE_VERSION, &id, "cd".repeat(48), None, None)
        .is_err());
    start(&mut server).unwrap();
    assert!(start(&mut server).is_err());
    server.drop_peer_state();
    server
        .work_live(LIVE_VERSION, &id, "ef".repeat(48), None, None)
        .unwrap();
    let monitor = server.alerts.as_mut().unwrap();
    assert_eq!(monitor.live[&nonce].token, "ef".repeat(48));
    monitor.reconcile(&[]);
    assert!(server
        .work_live(LIVE_VERSION, &id, "cd".repeat(48), None, None)
        .is_err());
    server.activity = Some(activity::Subscription::new(source.subscribe(), false));
    server
        .activity
        .as_mut()
        .unwrap()
        .snapshot(false, false)
        .unwrap();
    let mut next = feed();
    next.items[0].revision = "r2".into();
    source.send_replace(Some(Ok(next)));
    assert!(start(&mut server).is_err());
    server
        .activity
        .as_mut()
        .unwrap()
        .snapshot(false, false)
        .unwrap();
    assert!(start(&mut server).is_err());
}

#[tokio::test]
async fn exact_worker_runs_survive_reconnect_but_not_revocation() {
    let mut store = Store::ephemeral();
    store.load().unwrap();
    let mut device = Device {
        activity: true,
        ..Device::default()
    };
    let trust = [42; 32];
    store.pair(&trust, &device).await.unwrap();
    let token = "01".repeat(48);
    store.register_token(&trust, &token).await.unwrap();
    assert_eq!(
        store.registered_token(&trust).await.unwrap().unwrap(),
        token
    );
    assert!(store.registered_token(&[2; 32]).await.unwrap().is_none());
    let mut work = feed();
    let item = &mut work.items[0];
    item.state = "working".into();
    let mut other = item.workers[0].clone();
    other.run = Some("second".into());
    item.workers.push(other);
    let mut tracker = Tracker::new(trust, Watches::new());
    tracker
        .watch(&store, &item.id, Workers::new(item).unwrap())
        .unwrap();
    let mut tracker = Tracker::new(trust, store.watches().unwrap());
    work.items[0].workers[0].state = "finished".into();
    work.items[0].workers[1].state = "finished".into();
    work.items[0].workers[1].run = Some("different".into());
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
    work.items[0].workers[1].run = Some("second".into());
    tracker.observe(&store, &work).unwrap();
    assert_eq!(tracker.queue.pop_front().unwrap().id, "question");
    assert!(store.watches().unwrap().is_empty());
    tracker.observe(&store, &work).unwrap();
    assert!(tracker.queue.is_empty());
    device.activity = false;
    store.remember(&device).unwrap();
    device.activity = true;
    store.remember(&device).unwrap();
    assert!(store.registered_token(&trust).await.unwrap().is_none());
    store.register_token(&trust, &token).await.unwrap();
    store.enable(false).unwrap();
    assert!(store.registered_token(&trust).await.unwrap().is_none());
    store.register_token(&trust, &token).await.unwrap();
    store.forget().await.unwrap();
    assert!(store.registered_token(&trust).await.unwrap().is_none());
}
