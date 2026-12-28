use super::*;
use crate::agent::model::ChatStream;
use crate::storage::events::Usage;
use futures_util::future::BoxFuture;

const PLAN: &str = r#"{"steps":["Inspect the checkout.","Reproduce the error."],"verify":"Check the console for the error."}"#;
const ACTION: &str =
    "Plan: Inspect the checkout.\nReproduce the error.\nCheck the console for the error.";

fn reply(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::Text(text.into()),
        StreamEvent::Finish("stop".into()),
    ]
}

struct Provider {
    model: ScriptedModel,
    requests: Mutex<Vec<(Vec<ChatMessage>, bool)>>,
}

impl ModelClient for Provider {
    fn model_id(&self) -> &str {
        self.model.model_id()
    }

    fn chat_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolSpec>,
    ) -> BoxFuture<'_, crate::error::Result<ChatStream>> {
        self.requests
            .lock()
            .unwrap()
            .push((messages, !tools.is_empty()));
        self.model.chat_stream(Vec::new(), Vec::new())
    }
}

struct Task {
    run: AgentRun,
    steer: mpsc::UnboundedSender<SteerMsg>,
    events: mpsc::UnboundedReceiver<RunEvent>,
    calls: Arc<AtomicUsize>,
    provider: Arc<Provider>,
}

fn task<const N: usize>(replies: [Vec<StreamEvent>; N]) -> Task {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut tools = ToolRegistry::empty();
    tools.add_local(Arc::new(EchoTool {
        calls: calls.clone(),
    }));
    let provider = Arc::new(Provider {
        model: ScriptedModel {
            replies: Mutex::new(replies.into()),
            default: reply("DONE: checked"),
        },
        requests: Mutex::default(),
    });
    let (tx, steer) = mpsc::unbounded_channel();
    let (events, rx) = mpsc::unbounded_channel();
    let run = AgentRun::new(
        Some(provider.clone()),
        Arc::new(tools),
        Arc::new(AllowAll),
        Arc::new(SilentOverlay),
        RunConfig::default(),
        "check the console".into(),
        WindowContext {
            title: "private title".into(),
            ..WindowContext::unknown()
        },
        RunChannels {
            steer,
            events,
            cancel: Default::default(),
        },
    )
    .with_plan_review();
    Task {
        run,
        steer: tx,
        events: rx,
        calls,
        provider,
    }
}

#[tokio::test]
async fn remote_direct_review_precedes_normal_tool_confirmation() {
    for answer in ["deny", "steer", "approve"] {
        let (tx, steer) = mpsc::unbounded_channel();
        let (events, mut rx) = mpsc::unbounded_channel();
        let command = "Close the last two tabs in Brave";
        let run = AgentRun::new(
            None,
            Arc::new(ToolRegistry::empty()),
            Arc::new(crate::safety::DefaultGate::new()),
            Arc::new(SilentOverlay),
            RunConfig::default(),
            command.into(),
            WindowContext::unknown(),
            RunChannels {
                steer,
                events,
                cancel: Default::default(),
            },
        )
        .with_remote_review();
        let work = tokio::spawn(run.run());
        let Some(RunEvent::ReviewPlan { action, respond }) = rx.recv().await else {
            panic!("expected direct plan before tool approval")
        };
        assert_eq!(action, format!("Plan: Run on your Mac: {command}"));
        match answer {
            "steer" => tx.send(SteerMsg::Steer("Open one instead".into())).unwrap(),
            "approve" => {
                respond.send(true).unwrap();
                let Some(RunEvent::NeedsApproval { action, respond }) = rx.recv().await else {
                    panic!("expected normal tool confirmation")
                };
                assert!(action.contains("last 2 tabs"));
                respond.send(false).unwrap();
            }
            _ => respond.send(false).unwrap(),
        }
        assert!(matches!(work.await.unwrap(), RunOutcome::Cancelled));
        assert!(matches!(
            rx.recv().await,
            Some(RunEvent::Finished {
                first_action: None,
                ..
            })
        ));
    }
}

#[tokio::test]
async fn no_consent_means_no_context_or_dispatch() {
    for answer in ["deny", "drop", "cancel"] {
        let mut t = task([reply(PLAN), tool_call_events()]);
        let cancel = t.run.cancel.clone();
        let work = tokio::spawn(t.run.run());
        let Some(RunEvent::ReviewPlan { action, respond }) = t.events.recv().await else {
            panic!("expected a plan")
        };
        assert_eq!(action, ACTION);
        match answer {
            "deny" => respond.send(false).unwrap(),
            "drop" => drop(respond),
            _ => cancel.cancel(),
        }
        assert!(matches!(work.await.unwrap(), RunOutcome::Cancelled));
        assert!(matches!(
            t.events.recv().await,
            Some(RunEvent::Finished { steps, first_action: None, .. }) if steps.is_empty()
        ));
        assert_eq!(t.calls.load(Ordering::SeqCst), 0);
        let requests = t.provider.requests.lock().unwrap();
        let [(request, false)] = requests.as_slice() else {
            panic!("unexpected execution")
        };
        assert_eq!(request[1].content.as_deref(), Some("check the console"));
        assert!(!serde_json::to_string(request)
            .unwrap()
            .contains("private title"));
    }
}

#[tokio::test]
async fn consent_starts_the_reviewed_plan_but_does_not_approve_a_tool() {
    struct Confirm;
    impl SafetyGate for Confirm {
        fn decide(&self, _: &str, _: &Value) -> Decision {
            Decision::Ask("Send request?".into())
        }
    }
    for allow_tool in [false, true] {
        let mut t = task([reply(PLAN), tool_call_events()]);
        t.run.gate = Arc::new(Confirm);
        let work = tokio::spawn(t.run.run());
        let Some(RunEvent::ReviewPlan { respond, .. }) = t.events.recv().await else {
            panic!()
        };
        respond.send(true).unwrap();
        let Some(RunEvent::NeedsApproval { action, respond }) = t.events.recv().await else {
            panic!()
        };
        assert_eq!(action, "Send request?");
        assert_eq!(t.calls.load(Ordering::SeqCst), 0);
        respond.send(allow_tool).unwrap();
        let result = work.await.unwrap();
        assert_eq!(
            result.status_label(),
            if allow_tool { "done" } else { "cancelled" }
        );
        assert_eq!(t.calls.load(Ordering::SeqCst), usize::from(allow_tool));
        let requests = t.provider.requests.lock().unwrap();
        let (execution, tools) = &requests[1];
        assert!(*tools);
        assert!(execution[1]
            .content
            .as_deref()
            .unwrap()
            .contains("private title"));
        assert_eq!(execution[2].content.as_deref(), Some(ACTION));
    }
}

#[tokio::test]
async fn steering_withdraws_the_prompt_and_requires_consent_to_the_revision() {
    let next = r#"{"steps":["Read the console."],"verify":"Check for warnings."}"#;
    let mut t = task([reply(PLAN), reply(next), tool_call_events()]);
    let work = tokio::spawn(t.run.run());
    let Some(RunEvent::ReviewPlan { respond: stale, .. }) = t.events.recv().await else {
        panic!()
    };
    t.steer
        .send(SteerMsg::Steer("Just look for warnings".into()))
        .unwrap();
    let Some(RunEvent::ReviewPlan { action, respond }) = t.events.recv().await else {
        panic!()
    };
    assert!(stale.send(true).is_err());
    assert_eq!(action, "Plan: Read the console.\nCheck for warnings.");
    respond.send(false).unwrap();
    assert!(matches!(work.await.unwrap(), RunOutcome::Cancelled));
    assert_eq!(t.calls.load(Ordering::SeqCst), 0);
    let requests = t.provider.requests.lock().unwrap();
    let (revision, tools) = &requests[1];
    assert!(!tools);
    assert!(revision
        .last()
        .unwrap()
        .content
        .as_deref()
        .unwrap()
        .contains("Just look for warnings"));
}

#[tokio::test]
async fn a_plan_is_not_evidence_of_completion() {
    let mut t = task([vec![
        StreamEvent::Text(PLAN[..20].into()),
        StreamEvent::Text(PLAN[20..].into()),
        StreamEvent::Finish("completed".into()),
    ]]);
    let work = tokio::spawn(t.run.run());
    let Some(RunEvent::ReviewPlan { respond, .. }) = t.events.recv().await else {
        panic!()
    };
    respond.send(true).unwrap();
    assert!(matches!(work.await.unwrap(), RunOutcome::Stuck { note } if note.contains("verify")));
}

#[tokio::test]
async fn invalid_incomplete_or_over_budget_plans_never_offer_approval() {
    let mut expensive = reply(PLAN);
    expensive.push(StreamEvent::Usage(Usage {
        output_tokens: Some(99),
        ..Default::default()
    }));
    for (events, status) in [
        (expensive, "limit"),
        (tool_call_events(), "stuck"),
        (vec![StreamEvent::Text(PLAN.into())], "stuck"),
        (reply("DONE: checked"), "stuck"),
        (reply("NOT DONE: Which checkout?"), "question"),
        (reply(r#"{"steps":["Inspect."],"verify":""}"#), "stuck"),
        (reply(&PLAN.replace("Inspect", &"X".repeat(240))), "stuck"),
        (
            reply(&PLAN.replace("Inspect", "Read /Users/private")),
            "stuck",
        ),
    ] {
        let mut t = task([events, tool_call_events()]);
        t.run.config.max_output_tokens = 98;
        let work = tokio::spawn(t.run.run());
        assert!(matches!(
            t.events.recv().await,
            Some(RunEvent::Finished {
                first_action: None,
                ..
            })
        ));
        assert_eq!(work.await.unwrap().status_label(), status);
        assert_eq!(t.calls.load(Ordering::SeqCst), 0);
    }
}
