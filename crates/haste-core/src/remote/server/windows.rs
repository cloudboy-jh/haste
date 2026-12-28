//! A paired phone can request a native reading, not start a desktop session.
//! No model, daemon, foreground context or input driver is available here.
use super::*;
use crate::brain::{self, Report};
use crate::storage::{events::Attempt, Settings};
use crate::trace::{self, Intent, Route, Source, Verification};
use std::sync::RwLock;

impl Server {
    pub(super) fn new(store: Store, settings: Arc<RwLock<Settings>>) -> Result<Self> {
        Ok(Self {
            status: store.load()?,
            store,
            publish: |identity| Endpoint::publish(identity, None),
            endpoint: None,
            handshakes: JoinSet::new(),
            peer: None,
            deadline: None,
            candidate: None,
            trust: None,
            settings,
            latest: None,
        })
    }

    pub(super) async fn serve(
        mut self,
        mut controls: mpsc::UnboundedReceiver<Control>,
        state: watch::Sender<Status>,
    ) {
        if self.status.enabled && self.endpoint.is_none() {
            self.status.enabled = false;
            if let Err(message) = self.enable(true).await {
                self.status.error = Some(message.into());
            }
        }
        loop {
            if *state.borrow() != self.status {
                state.send_replace(self.status.clone());
            }
            let result = tokio::select! {
                biased;
                control = controls.recv() => {
                    let Some(control) = control else { return };
                    self.control(control).await
                }
                _ = async { sleep_until(self.deadline.unwrap()).await }, if self.deadline.is_some() => {
                    self.cancel_pairing();
                    Err("Pairing expired. Start pairing again on this PC.")
                }
                request = async { self.peer.as_mut().unwrap().read().await }, if self.peer.is_some() => {
                    match request {
                        Some(request) => self.request(request).await,
                        None => self.disconnect(),
                    }
                }
                hello = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some((peer, request)))) = hello {
                        self.hello(peer, request).await
                    } else { Ok(()) }
                }
                connection = async { self.endpoint.as_mut().unwrap().accept().await },
                    if self.endpoint.is_some() && self.handshakes.len() < MAX_HANDSHAKES => {
                    self.accept(connection)
                }
            };
            if let Err(error) = result {
                self.status.error = Some(error.into());
            }
        }
    }

    pub(super) fn clear_requests(&mut self) {
        self.latest = None;
    }

    pub(super) fn answer(&mut self, request: Request) -> Option<Value> {
        let (raw, input) = match request {
            Request::Command {
                id,
                text,
                automatic,
            } => (id, Some((text, automatic))),
            Request::Lookup { id } => (id, None),
            _ => return None,
        };
        let id = Uuid::parse_str(&raw).ok()?;
        let result = |status: &str, message: &str| {
            Some(json!({"type":"result", "id":raw, "status":status, "message":message}))
        };
        if let Some((text, automatic)) = input {
            // Reserve even denied IDs. A grant, reconnect or crash must never
            // turn a retry into a new execution. Lookups cannot reserve an ID.
            match self.store.reserve(id) {
                Ok(true) => {
                    let (verified, message) = self.execute(id, &text, automatic);
                    if let Err(error) = self.store.save_receipt(id, verified) {
                        self.status.error = Some(error.into());
                    }
                    self.latest = Some((id, verified, message));
                }
                Ok(false) => (),
                Err(error) => return result("blocked", error),
            }
        }
        if let Some((_, verified, message)) = self.latest.as_ref().filter(|(key, ..)| *key == id) {
            return result(if *verified { "verified" } else { "blocked" }, message);
        }
        match self.store.receipt(id) {
            Ok(Some(true)) => return result("verified", "This PC completed the request."),
            Ok(Some(false)) => return result("blocked", "This PC blocked the request."),
            Ok(None) => (),
            Err(error) => self.status.error = Some(error.into()),
        }
        result(
            "unknown",
            "The result is unavailable. Check the PC before trying again.",
        )
    }

    fn execute(&self, id: Uuid, text: &str, automatic: bool) -> (bool, String) {
        // The v1 client submits text for typed, spoken and preset commands alike.
        let mut request = trace::Request::new(std::time::Instant::now(), Source::Phone)
            .with_input(trace::Activation::Submit, trace::Input::Unknown);
        request.trace.id = id.to_string();
        request.route(Route::Native);
        if automatic || !uptime_request(text) {
            request.finish(trace::Status::Blocked, Verification::NotRun);
            return (
                false,
                "This PC only supports uptime commands. Try “Check uptime”.".into(),
            );
        }
        request.trace.intents.push(Intent::Uptime);
        if !self
            .status
            .device
            .as_ref()
            .is_some_and(|phone| phone.uptime)
        {
            request.finish(trace::Status::Access, Verification::NotRun);
            return (
                false,
                "Allow System uptime for this iPhone in Haste → Settings → Devices on the PC."
                    .into(),
            );
        }
        let started = std::time::Instant::now();
        request.trace.timing.first_action_ms = Some(request.offset(started));
        let reading = crate::actions::report::read(Report::Uptime, &self.settings.read().unwrap());
        request.trace.report.attempts.push(Attempt {
            action: "desktop_report".into(),
            strategy: "win32".into(),
            requested: 1,
            completed: u32::from(reading.is_ok()),
            ms: started.elapsed().as_millis() as u64,
            code: if reading.is_ok() { "ok" } else { "unavailable" }.into(),
        });
        match reading {
            Ok(message) => {
                request.finish(trace::Status::Completed, Verification::Read);
                (true, message)
            }
            Err(_) => {
                request.finish(trace::Status::Failed, Verification::Unconfirmed);
                (false, "This PC could not read system uptime.".into())
            }
        }
    }
}

fn uptime_request(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    let command = text
        .strip_prefix("haste, ")
        .or_else(|| text.strip_prefix("haste "))
        .unwrap_or(&text);
    let command = brain::request(command.trim_end_matches(['.', '?', '!']));
    // The shared desktop grammar also recognizes explicitly Mac-targeted questions.
    brain::report(command) == Some(Report::Uptime)
        && !command
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| matches!(word, "mac" | "macs" | "macbook" | "macbooks"))
}

#[cfg(test)]
mod tests;
