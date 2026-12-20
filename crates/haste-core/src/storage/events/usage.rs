use super::Report;
use crate::storage::Settings;
use serde_json::Value;

/// Provider snapshots are cumulative for one request, not per-chunk deltas.
#[derive(Debug, Default, Clone, Copy)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost: Option<f64>,
}

impl Usage {
    pub(crate) fn from_provider(value: &Value) -> Option<Self> {
        let input = value["input_tokens"]
            .as_u64()
            .or_else(|| value["prompt_tokens"].as_u64());
        let output = value["output_tokens"]
            .as_u64()
            .or_else(|| value["completion_tokens"].as_u64());
        let total = value["total_tokens"].as_u64();
        let cost = value["cost"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0);
        if input.is_none() && output.is_none() && cost.is_none() {
            return None;
        }
        Some(Self {
            input_tokens: input.or_else(|| total?.checked_sub(output?)),
            output_tokens: output.or_else(|| total?.checked_sub(input?)),
            cost,
        })
    }

    fn price(self, settings: &Settings) -> Option<f64> {
        if let Some(cost) = self.cost {
            return Some(cost);
        }
        let (input, output) = (settings.input_price, settings.output_price);
        if !(input > 0.0 && output > 0.0) {
            return None;
        }
        Some(
            (self.input_tokens? as f64 * input + self.output_tokens? as f64 * output) / 1_000_000.0,
        )
    }
}

pub struct ModelCall {
    local: bool,
    previous_cost: Option<f64>,
    usage: Usage,
}

impl Report {
    /// Count even failed or interrupted requests. Until usage arrives this
    /// task's total cost is unknown, not the subtotal for earlier requests.
    pub fn start_call(&mut self) -> ModelCall {
        let previous_cost = if self.model_calls == 0 {
            Some(0.0)
        } else {
            self.cost
        };
        self.model_calls = self.model_calls.saturating_add(1);
        self.cost = None;
        ModelCall {
            local: false,
            previous_cost,
            usage: Usage::default(),
        }
    }

    /// Local token usage never incurs provider charges, even if the model
    /// fails before supplying counts or cloud pricing is configured.
    pub fn start_local_call(&mut self) -> ModelCall {
        let mut call = self.start_call();
        self.local_calls = self.local_calls.saturating_add(1);
        self.cost = call.previous_cost;
        call.local = true;
        call
    }
}

impl ModelCall {
    pub fn update(&mut self, report: &mut Report, usage: Usage, settings: &Settings) {
        fn update_total(total: &mut u64, last: &mut Option<u64>, next: Option<u64>) {
            let previous = last.unwrap_or_default();
            *last = (*last).max(next);
            *total = total.saturating_add(last.unwrap_or_default() - previous);
        }
        update_total(
            &mut report.input_tokens,
            &mut self.usage.input_tokens,
            usage.input_tokens,
        );
        update_total(
            &mut report.output_tokens,
            &mut self.usage.output_tokens,
            usage.output_tokens,
        );
        if self.local {
            return;
        }
        self.usage.cost = usage.cost.or(self.usage.cost);
        report.cost = self
            .previous_cost
            .zip(self.usage.price(settings))
            .map(|(previous, price)| previous + price)
            .filter(|sum| sum.is_finite() && *sum >= 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn snapshots_merge_without_double_counting_and_provider_cost_wins() {
        let settings = Settings {
            input_price: 1.0,
            output_price: 2.0,
            ..Settings::default()
        };
        let mut report = Report::default();
        let mut call = report.start_call();
        let partial = Usage::from_provider(&json!({"prompt_tokens":100})).unwrap();
        call.update(&mut report, partial, &settings);
        assert_eq!(report.cost, None);
        let final_usage =
            Usage::from_provider(&json!({"total_tokens":150,"completion_tokens":50})).unwrap();
        call.update(&mut report, final_usage, &settings);
        call.update(&mut report, final_usage, &settings);
        assert_eq!((report.input_tokens, report.output_tokens), (100, 50));
        assert_eq!(report.cost, Some(0.0002));
        let mut next = report.start_call();
        let free =
            Usage::from_provider(&json!({"input_tokens":30,"output_tokens":2,"cost":0})).unwrap();
        next.update(&mut report, free, &settings);
        assert_eq!(
            (
                report.model_calls,
                report.input_tokens,
                report.output_tokens
            ),
            (2, 130, 52)
        );
        assert_eq!(report.cost, Some(0.0002));
    }

    #[test]
    fn missing_rates_and_interrupted_requests_do_not_fabricate_totals() {
        let settings = Settings {
            input_price: 1.0,
            output_price: 0.0,
            ..Settings::default()
        };
        let mut report = Report::default();
        let mut call = report.start_call();
        let usage =
            Usage::from_provider(&json!({"input_tokens":2,"output_tokens":4,"cost":-1})).unwrap();
        call.update(&mut report, usage, &settings);
        assert_eq!(report.cost, None);
        let cost_only = Usage::from_provider(&json!({"cost":0.5})).unwrap();
        call.update(&mut report, cost_only, &settings);
        assert_eq!(report.cost, Some(0.5));
        report.start_call(); // cancelled before receiving any usage
        report
            .start_call()
            .update(&mut report, cost_only, &settings);
        assert_eq!(report.model_calls, 3);
        assert_eq!(report.cost, None);
    }
}
