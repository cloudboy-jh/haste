//! History owns the text. Only a retained trace with the same request ID is exportable.
use super::*;
use haste_core::{storage::events::Report, trace::Trace};

impl SettingsState {
    fn trace(&self, id: &str) -> Option<&Trace> {
        self.traces
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|t| t.id == id)
    }

    fn diagnostic_json(&self, id: &str) -> Result<String, String> {
        let trace = self
            .trace(id)
            .ok_or("This diagnostic report is no longer available.")?;
        serde_json::to_string_pretty(trace)
            .map_err(|error| format!("Could not prepare the diagnostic report: {error}"))
    }

    fn copy_diagnostic(&mut self, id: &str) {
        let copied = self.diagnostic_json(id).and_then(|json| {
            haste_core::clipboard::copy_text(&json).map_err(|error| error.message)
        });
        self.notice = Some(match copied {
            Ok(()) => "Copied diagnostic report without task or dictation text.".into(),
            Err(message) => message,
        });
    }
}

fn field(p: Paint, label: &str, value: &str) -> El {
    row().gap(12.0).child(p.caption(label).w(108.0)).child(
        text(value)
            .font(p.k.ty.ui)
            .color(p.k.c.text_base)
            .min_w(0.0)
            .grow(1.0)
            .wrap_anywhere()
            .selectable(true),
    )
}

fn rule(p: Paint) -> El {
    el().h(p.hair)
        .mt(5.0)
        .mb(5.0)
        .fill(p.k.c.border_muted)
        .a11y_hidden()
}

fn attempts(mut body: El, p: Paint, report: &Report) -> El {
    for (i, attempt) in report.attempts.iter().enumerate() {
        let label = if report.attempts.len() == 1 {
            "Attempt".into()
        } else {
            format!("Attempt {}", i + 1)
        };
        let outcome = format!(
            "{} via {} · {}/{} · {} ms · {}",
            attempt.action,
            attempt.strategy,
            attempt.completed,
            attempt.requested,
            attempt.ms,
            attempt.code
        );
        body = body.child(field(p, &label, &outcome));
        if let Some(reason) = attempt.explanation() {
            body = body.child(p.caption(reason).wrap_anywhere());
        }
    }
    body
}

fn tokens(p: Paint, report: &Report) -> El {
    if report.model_calls > 0 && report.input_tokens == 0 && report.output_tokens == 0 {
        return field(p, "Tokens", "Not reported");
    }
    field(
        p,
        "Reported tokens",
        &format!("{} in · {} out", report.input_tokens, report.output_tokens),
    )
}

fn details(p: Paint, t: &Trace) -> El {
    let mut body = col()
        .gap(5.0)
        .px(14.0)
        .pb(14.0)
        .child(field(p, "Request ID", &t.id))
        .child(field(p, "Source", &t.origin_label()));
    if let Some(destination) = t.destination {
        body = body.child(field(p, "Destination", &destination.to_string()));
    }
    if t.retries > 0 {
        body = body.child(field(p, "Retries", &t.retries.to_string()));
    }
    body = body
        .child(field(p, "Mode", &t.mode.to_string()))
        .child(field(p, "Route", &t.route.to_string()));
    for (i, intent) in t.intents.iter().enumerate() {
        body = body.child(field(
            p,
            if i == 0 { "Intent" } else { "" },
            &intent.to_string(),
        ));
    }
    body = attempts(body, p, &t.report)
        .child(field(p, "Status", &t.status.to_string()))
        .child(field(p, "Verification", &t.verification.to_string()))
        .child(rule(p))
        .child(field(
            p,
            "Model calls",
            &format!(
                "{} local · {} provider · {} agent",
                t.report.local_calls,
                t.provider_calls,
                t.agent_calls()
            ),
        ))
        .child(tokens(p, &t.report))
        .child(field(
            p,
            "Provider cost",
            &match t.provider_cost {
                Some(0.0) => "$0.00".into(),
                amount => data::cost(amount),
            },
        ))
        .child(rule(p));
    let mut times = col().gap(4.0);
    for (label, ms) in t.metrics() {
        let elapsed = if ms > 0.0 && ms < 0.1 {
            "< 0.1 ms".into()
        } else {
            format!("{ms:.1} ms")
        };
        times = times.child(
            row()
                .gap(12.0)
                .child(p.caption(label).min_w(0.0).grow(1.0))
                .child(p.value(&elapsed)),
        );
    }
    let heading = match t.warm {
        Some(true) => "Timing · Warm start",
        Some(false) => "Timing · Cold start",
        None => "Timing",
    };
    let id = t.id.clone();
    body.child(p.section(heading, times)).child(rule(p)).child(
        row()
            .center_y()
            .flex_wrap()
            .gap(8.0)
            .child(p.button("Copy diagnostic report", move |s| s.copy_diagnostic(&id)))
            .child(p.caption("No task or dictation text.")),
    )
}

pub(crate) fn view(s: &SettingsState, p: Paint, id: &str, saved: Option<&Report>) -> El {
    let trace = s.trace(id);
    // Old task reports default missing numbers to zero. Never infer a zero-call
    // route, provider bill or verification from those defaults.
    let saved = saved.filter(|r| !r.attempts.is_empty() || r.model_calls > 0);
    let unavailable = match &s.traces {
        None => "Loading execution receipts…",
        Some(Err(_)) => "Couldn’t load diagnostics. Reopen History to try again.",
        Some(Ok(_)) => "No diagnostic trace available for this entry.",
    };
    if trace.is_none() && saved.is_none() {
        return p.caption(unavailable);
    }
    let expanded = s.expanded_receipt.as_deref() == Some(id);
    let chevron = if expanded {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };
    let id = id.to_owned();
    let mut toggle = row()
        .key("receipt-toggle")
        .role("button")
        .label(if expanded {
            "Hide execution receipt"
        } else {
            "Show execution receipt"
        })
        .expanded(expanded)
        .focusable(true)
        .focus_ring(1.5, -1.0, p.k.c.border_focus)
        .radius(12.0)
        .hover(p.k.c.hover)
        .press(p.k.c.pressed)
        .min_h(42.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .on_press(move |s: &mut SettingsState, _: &mut Tx| {
            s.expanded_receipt = (!expanded).then(|| id.clone());
        })
        .child(icon(chevron, 16.0).color(p.k.c.icon_muted).a11y_hidden())
        .child(p.value("Execution receipt"))
        .child(spacer());
    if let Some(t) = trace {
        let n = t.report.model_calls;
        toggle =
            toggle.child(p.caption(&format!("{n} model call{}", if n == 1 { "" } else { "s" })));
    }
    let mut panel = p.surface("execution-receipt").w_full().child(toggle);
    if expanded {
        if let Some(t) = trace {
            panel = panel.child(details(p, t));
        } else if let Some(report) = saved {
            let mut body = attempts(col().px(14.0).pb(14.0).gap(5.0), p, report);
            if report.model_calls > 0 {
                body = body
                    .child(field(p, "Model calls", &report.model_calls.to_string()))
                    .child(tokens(p, report));
                if report.cost.is_some() {
                    body = body.child(field(p, "Estimated cost", &data::cost(report.cost)));
                }
            }
            panel = panel.child(body.child(p.caption(unavailable)));
        }
    }
    panel
}

#[cfg(test)]
#[test]
fn diagnostic_export_follows_the_request_not_the_latest_record() {
    use haste_core::trace::{Activation, Input, Source};
    let mut state = SettingsState::new(
        Settings::default(),
        Vec::new(),
        UiActions {
            dispatch: Arc::new(|_| unreachable!()),
        },
    );
    state.dictated.push(DictationEntry {
        id: "run-1".into(),
        timestamp_unix_ms: 100,
        text: "Private words".into(),
        app: "Private editor".into(),
        duration_ms: 200,
        inserted: true,
    });
    state.traces = Some(Ok(vec![
        Trace {
            id: "run-2".into(),
            ..Default::default()
        },
        Trace {
            id: "run-1".into(),
            source: Source::Shortcut,
            origin: Some(Source::Shortcut.origin(Activation::Hold, Input::Voice)),
            route: haste_core::trace::Route::Dictation,
            ..Default::default()
        },
    ]));
    let json = state.diagnostic_json("run-1").unwrap();
    let report: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(report["id"], "run-1");
    assert_eq!(report["origin"]["device"], "desktop");
    assert_eq!(report["origin"]["surface"], "shortcut");
    assert_eq!(report["origin"]["activation"], "hold");
    assert_eq!(report["origin"]["input"], "voice");
    #[cfg(windows)]
    assert_eq!(report["origin"]["platform"], "windows");
    assert!(!json.contains("Private"));
    assert!(!json.contains("run-2"));
    state.traces = Some(Ok(Vec::new()));
    assert!(state.diagnostic_json("run-1").is_err());
}
