//! Cua accepts several step shapes. Reject ambiguous shapes and cross-app
//! retargeting: a batch has just one approval and must have just one scope.

use super::{action, Action, ApprovalPolicy, DefaultGate, Value, NEED_PID};

const INDIVIDUAL: &str = "Make these calls individually so each action can be checked";

impl DefaultGate {
    pub(super) fn batch(
        &self,
        args: &Value,
        mut pid: Option<u32>,
        mut app: Option<String>,
        policy: ApprovalPolicy,
    ) -> Result<(String, Action), &'static str> {
        if policy == ApprovalPolicy::Strict || args.get("target").is_some() {
            return Err(INDIVIDUAL);
        }
        let steps = args["steps"]
            .as_array()
            .filter(|s| (1..=64).contains(&s.len()))
            .ok_or(INDIVIDUAL)?;
        let mut action = Action::Routine("Work in");
        for step in steps {
            let (tool, inner) = unpack(step)?;
            if !matches!(
                tool,
                "click"
                    | "double_click"
                    | "right_click"
                    | "set_value"
                    | "type_text"
                    | "press_key"
                    | "scroll"
                    | "drag"
                    | "move_cursor"
            ) {
                return Err(INDIVIDUAL);
            }
            if let Some(next) = self.target(inner)? {
                if pid.is_some_and(|p| p != next) {
                    return Err(INDIVIDUAL);
                }
                if pid.is_none() {
                    app = Some(self.process(next)?);
                    pid = Some(next);
                }
            } else if pid.is_none() || inner.get("target").is_some() {
                return Err(NEED_PID);
            }
            for check in [step.get("expect"), step.get("wait_for")]
                .into_iter()
                .flatten()
            {
                if let Some(array) = check.as_array() {
                    for item in array {
                        self.check_observation(item, pid)?;
                    }
                } else {
                    self.check_observation(check, pid)?;
                }
            }
            action = action::classify(tool, inner)?;
            if matches!(action, Action::Confirm(_)) && steps.len() > 1 {
                return Err(INDIVIDUAL);
            }
        }
        if let Some(observe) = args.get("observe").filter(|v| !v.is_boolean()) {
            self.check_observation(observe, pid)?;
        }
        Ok((app.ok_or(NEED_PID)?, action))
    }

    fn check_observation(&self, args: &Value, pid: Option<u32>) -> Result<(), &'static str> {
        if self.target(args)?.is_some_and(|p| Some(p) != pid) {
            return Err(INDIVIDUAL);
        }
        Ok(())
    }
}

fn unpack(step: &Value) -> Result<(&str, &Value), &'static str> {
    let fields = step.as_object().ok_or(INDIVIDUAL)?;
    let mut keys = fields
        .keys()
        .map(String::as_str)
        .filter(|key| !matches!(*key, "expect" | "wait_for" | "timeout_ms" | "tool"));
    match step.get("tool") {
        Some(tool) => {
            let name = tool.as_str().ok_or(INDIVIDUAL)?;
            match step.get("args") {
                Some(args) if keys.eq(["args"]) => Ok((name, args)),
                Some(_) => Err(INDIVIDUAL),
                None => Ok((name, step)),
            }
        }
        None => {
            let name = keys.next().ok_or(INDIVIDUAL)?;
            if keys.next().is_some() {
                return Err(INDIVIDUAL);
            }
            Ok((name, &step[name]))
        }
    }
}
