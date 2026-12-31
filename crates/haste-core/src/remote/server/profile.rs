//! A read-only projection of retained counts and saved terms. Never serialize
//! Settings, the full statistics report, or an underlying storage error.
use super::transport::REPLY_LIMIT;
use crate::{
    remote::snapshot,
    storage::{events, Settings},
};
use serde_json::{json, Value};

pub(super) const UNAVAILABLE: &str = "Could not read Profile on your Mac.";

pub(super) fn read() -> Result<Value, String> {
    capture(snapshot::settings, events::profile)
}

pub(super) fn capture(
    mut policy: impl FnMut() -> Result<Settings, String>,
    statistics: impl FnOnce(&Settings) -> crate::error::Result<events::Profile>,
) -> Result<Value, String> {
    let settings = policy()?;
    // As on the Mac, pausing collection does not erase retained counts.
    let stats = statistics(&settings).map_err(|_| UNAVAILABLE)?;
    // The statistics store can wait on a file lock. Recheck the console and
    // privacy settings before releasing any part of the result.
    let current = policy()?;
    if current.excluded_apps != settings.excluded_apps
        || current.app_allowlist != settings.app_allowlist
        || current.statistics != settings.statistics
        || current.retention_days != settings.retention_days
        || current.vocabulary != settings.vocabulary
    {
        return Err("Mac settings changed. Refresh Profile to try again.".into());
    }
    let mut profile = json!({
        "days":settings.retention_days, "statistics":settings.statistics,
        "words":stats.words, "tasks":stats.tasks, "successes":stats.successes,
        "vocabularyCount":settings.vocabulary.len(),
    });
    // events::profile ranks sanitized executable basenames by task count.
    profile["apps"] = stats
        .apps
        .into_iter()
        .filter(|(name, _, _)| snapshot::allowed_name(name, &settings.excluded_apps))
        .take(5)
        .map(|(name, tasks, _)| json!({"name":name, "tasks":tasks}))
        .collect();
    // Reserve space for the envelope, counters and five 64-byte app names.
    // Terms have no controls, so only quotes and backslashes expand in JSON.
    let mut remaining = REPLY_LIMIT - 2048;
    profile["vocabulary"] = settings
        .vocabulary
        .into_iter()
        .filter(|term| {
            if term.len() > remaining || term.contains(char::is_control) {
                return false;
            }
            let escapes = term.bytes().filter(|&b| matches!(b, b'"' | b'\\')).count();
            let size = term.len() + escapes + 3; // quotes and comma
            if size > remaining {
                return false;
            }
            remaining -= size;
            true
        })
        .map(Value::String)
        .collect();
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_protected_and_excluded_names_before_ranking_and_omits_private_fields() {
        let profile = capture(
            || {
                Ok(Settings {
                    excluded_apps: vec!["Google Chrome".into(), "Apple Music".into()],
                    vocabulary: vec!["open eye=OpenAI".into()],
                    project_roots: vec!["private".into()],
                    statistics: false,
                    retention_days: 7,
                    ..Settings::default()
                })
            },
            |_| {
                Ok(events::Profile {
                    words: 86,
                    tasks: 45,
                    successes: 23,
                    input_tokens: 300,
                    cost: Some(2.0),
                    apps: [
                        "chrome",
                        "securityagent",
                        "music",
                        "code",
                        "brave",
                        "zed",
                        "finder",
                        "terminal",
                        "cursor",
                    ]
                    .into_iter()
                    .zip((1..=9).rev())
                    .map(|(app, tasks)| (app.into(), tasks, 0))
                    .collect(),
                    ..events::Profile::default()
                })
            },
        )
        .unwrap();
        assert_eq!(
            profile,
            json!({
                "days":7, "statistics":false, "words":86, "tasks":45, "successes":23,
                "apps":[{"name":"code","tasks":6}, {"name":"brave","tasks":5},
                    {"name":"zed","tasks":4}, {"name":"finder","tasks":3},
                    {"name":"terminal","tasks":2}],
                "vocabulary":["open eye=OpenAI"], "vocabularyCount":1
            })
        );
    }

    #[test]
    fn vocabulary_fits_one_frame_without_splitting_terms_or_losing_the_total() {
        let profile = capture(
            || {
                Ok(Settings {
                    vocabulary: vec![
                        "x".repeat(REPLY_LIMIT),
                        "東京".into(),
                        "\"\\".repeat(15_000),
                        "\"".repeat(2_000),
                        "last".into(),
                    ],
                    ..Settings::default()
                })
            },
            |_| Ok(events::Profile::default()),
        )
        .unwrap();
        assert_eq!(profile["vocabularyCount"], 5);
        assert_eq!(
            profile["vocabulary"],
            json!(["東京", "\"\\".repeat(15_000), "last"])
        );
        let frame = json!({
            "type":"profile", "version":1, "id":uuid::Uuid::nil().to_string(), "profile":profile
        });
        assert!(serde_json::to_vec(&frame).unwrap().len() <= REPLY_LIMIT);
    }

    #[test]
    fn locked_mac_skips_statistics_and_storage_errors_do_not_expose_paths() {
        let result = capture(
            || Err("Locked".into()),
            |_| panic!("read statistics on a locked Mac"),
        );
        assert_eq!(result.unwrap_err(), "Locked");
        let result = capture(
            || Ok(Settings::default()),
            |_| Err(crate::error::Error::new("failed reading /Users/private")),
        );
        assert_eq!(result.unwrap_err(), UNAVAILABLE);
    }

    #[test]
    fn lock_or_changed_privacy_during_read_withholds_the_entire_profile() {
        let initial = Settings {
            vocabulary: vec!["private".into()],
            ..Settings::default()
        };
        for changed in [
            Err("Locked".to_owned()),
            Ok(Settings {
                excluded_apps: vec!["brave".into()],
                ..initial.clone()
            }),
            Ok(Settings::default()),
        ] {
            let mut policy = [Ok(initial.clone()), changed].into_iter();
            let result = capture(
                || policy.next().unwrap(),
                |_| Ok(events::Profile::default()),
            );
            assert!(result.is_err());
        }
    }
}
