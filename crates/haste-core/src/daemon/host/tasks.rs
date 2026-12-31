use super::feed;
use crate::overlay::TaskView;
#[cfg(target_os = "macos")]
use crate::session::live::PLAN;
use serde::{Deserialize, Serialize};

/// The authenticated desktop link carries no task title, transcript or native
/// approval. Only an explicitly shareable Mac review may carry private text.
#[derive(Serialize, Deserialize, PartialEq)]
pub(crate) struct Task {
    pub id: String,
    pub revision: String,
    pub waiting: bool,
    pub stopping: bool,
    pub paused: bool,
    #[cfg(target_os = "macos")]
    review: Option<Review>,
}

#[cfg(target_os = "macos")]
#[derive(Serialize, Deserialize, PartialEq)]
enum Review {
    Plan(String),
    Choice {
        prompt: String,
        options: Vec<String>,
    },
}

impl Task {
    pub(crate) fn from_view(id: &str, revision: &str, view: &TaskView, _share: bool) -> Self {
        Self {
            id: id.into(),
            revision: revision.into(),
            waiting: view.approval.is_some() && !view.stopping,
            stopping: view.stopping,
            paused: view.paused,
            #[cfg(target_os = "macos")]
            review: view
                .approval
                .as_ref()
                .filter(|_| _share && !view.stopping)
                .map(|prompt| {
                    if view.choices.is_empty() {
                        Review::Plan(prompt.clone())
                    } else {
                        Review::Choice {
                            prompt: prompt.clone(),
                            options: view.choices.clone(),
                        }
                    }
                }),
        }
    }

    pub(super) fn project(&self, item: &mut feed::Item) {
        let state = if self.stopping {
            feed::TaskState::Stopping
        } else if self.waiting {
            feed::TaskState::Waiting {
                #[cfg(target_os = "macos")]
                plan: matches!(self.review, Some(Review::Plan(_))),
                #[cfg(windows)]
                plan: false,
            }
        } else {
            feed::TaskState::Working {
                paused: self.paused,
            }
        };
        item.project_task(&self.revision, state);
    }

    pub(super) fn allows(&self, revision: &str, action: &str, text: &str) -> bool {
        if self.revision != revision || self.stopping {
            return false;
        }
        if !self.waiting {
            return action == "stop" && text == "stop";
        }
        #[cfg(target_os = "macos")]
        if action == "answer" {
            return match &self.review {
                Some(Review::Plan(_)) => PLAN.contains(&text),
                Some(Review::Choice { options, .. }) => options.iter().any(|s| s == text),
                None => false,
            };
        }
        false
    }

    #[cfg(target_os = "macos")]
    pub(super) fn shared_choice(&self, item: &feed::Item) -> Option<feed::Item> {
        if !self.waiting || self.stopping || item.revision != self.revision {
            return None;
        }
        let review = self.review.as_ref()?;
        let mut choice = item.clone();
        match review {
            Review::Plan(prompt) => choice.detail.clone_from(prompt),
            Review::Choice { prompt, options } => {
                choice.detail.clone_from(prompt);
                choice.action = Some("answer".into());
                choice.choices.clone_from(options);
            }
        }
        Some(choice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> TaskView {
        TaskView {
            id: 1,
            title: "private transcript".into(),
            activity: "private activity".into(),
            approval: Some("private prompt".into()),
            choices: Vec::new(),
            paused: false,
            selected: true,
            can_follow_up: false,
            stopping: false,
        }
    }

    fn item() -> feed::Item {
        feed::Item::from(crate::daemon::Record {
            id: "task".into(),
            source: "desktop".into(),
            kind: "task".into(),
            target: None,
            requested_ms: 1,
            executing_ms: Some(2),
            dispatched_ms: None,
            finished_ms: None,
            state: "approval".into(),
            revision: 3,
            changes: None,
        })
    }

    #[test]
    fn native_approvals_and_private_choices_never_cross_the_link() {
        let mut item = item();
        let mut view = view();
        for revision in ["1-approval", "2-choice"] {
            let task = Task::from_view(&item.id, revision, &view, false);
            assert!(!serde_json::to_string(&task).unwrap().contains("private"));
            task.project(&mut item);
            assert_eq!(item.available_action(), None);
            for text in ["Approve", "Deny", "Yes, run plan", "private account"] {
                assert!(!task.allows(revision, "answer", text));
            }
            assert!(!task.allows(revision, "stop", "stop"));
            view.choices.push("private account".into());
        }
    }

    #[test]
    fn stop_is_bound_to_the_current_running_or_paused_revision() {
        let mut view = view();
        view.approval = None;
        view.paused = true;
        let mut item = item();
        let paused = Task::from_view(&item.id, "1-paused", &view, false);
        paused.project(&mut item);
        assert_eq!(item.available_action(), Some("stop"));
        assert!(paused.allows("1-paused", "stop", "stop"));
        assert!(!paused.allows("1-running", "stop", "stop"));
        assert!(!paused.allows("1-paused", "stop", "other"));
        view.stopping = true;
        let stopping = Task::from_view(&item.id, "1-stopping", &view, false);
        stopping.project(&mut item);
        assert_eq!(item.available_action(), None);
        assert!(!stopping.allows("1-stopping", "stop", "stop"));
    }

    #[cfg(windows)]
    #[test]
    fn plans_still_require_the_pc() {
        let mut item = item();
        let plan = Task::from_view(&item.id, "1-approval", &view(), true);
        assert!(!serde_json::to_string(&plan).unwrap().contains("private"));
        plan.project(&mut item);
        assert_eq!(item.available_action(), None);
        assert!(!plan.allows(&item.revision, "answer", "Yes, run plan"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reviews_are_private_and_answers_require_the_current_offered_option() {
        let mut view = view();
        let mut item = item();
        let plan = Task::from_view(&item.id, "1-approval", &view, true);
        plan.project(&mut item);
        assert!(!serde_json::to_string(&item).unwrap().contains("private"));
        let review = plan.shared_choice(&item).unwrap();
        assert_eq!(review.detail, "private prompt");
        assert_eq!(review.choices, PLAN);
        assert!(plan.allows(&review.revision, "answer", "Yes, run plan"));
        assert!(!plan.allows(&review.revision, "answer", "Approve"));

        view.choices = vec!["Cancel".into(), "private account".into()];
        let choice = Task::from_view(&item.id, "2-choice", &view, true);
        assert!(choice.shared_choice(&item).is_none());
        assert!(!choice.allows(&item.revision, "answer", "private account"));
        choice.project(&mut item);
        assert_eq!(item.available_action(), None);
        assert!(!serde_json::to_string(&item).unwrap().contains("private"));
        let review = choice.shared_choice(&item).unwrap();
        assert_eq!(review.detail, "private prompt");
        assert_eq!(review.choices, view.choices);
        assert!(choice.allows(&review.revision, "answer", "private account"));
        assert!(!choice.allows(&review.revision, "answer", "Yes, run plan"));
        assert!(!choice.allows(&review.revision, "stop", "stop"));
    }
}
