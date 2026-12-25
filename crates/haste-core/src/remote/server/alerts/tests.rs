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
