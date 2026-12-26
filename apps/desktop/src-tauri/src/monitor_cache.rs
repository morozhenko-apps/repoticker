//! In-memory snapshot shared by the main card and the read-only usage balloon.
//! This is sanitized presentation data, not an OAuth credential store.

use serde::Serialize;
use serde_json::{json, Map, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct MonitorCache {
    state: Mutex<CacheState>,
}

struct CacheState {
    connected: bool,
    runner_state: Option<Value>,
    message: Option<String>,
}

impl Default for CacheState {
    fn default() -> Self {
        Self {
            connected: false,
            runner_state: None,
            // The OS keyring has not yet been checked by the UI monitor.
            // False here means "not verified yet", not "disconnected".
            message: Some("Checking GitHub connection...".into()),
        }
    }
}

const MAX_SUMMARY_BYTES: usize = 262_144;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const RATE_LIMIT: &str = "GitHub API rate limited. Monitoring will retry on its normal schedule.";

fn invalid_summary() -> String {
    "Invalid monitor summary.".into()
}

fn count(value: &Value) -> bool {
    value.is_null()
        || value
            .as_u64()
            .is_some_and(|number| number <= MAX_SAFE_INTEGER)
}

fn utc(value: &str) -> bool {
    if !value.is_ascii() || !matches!(value.len(), 20 | 24) {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[value.len() - 1] != b'Z'
        || (value.len() == 24
            && (bytes[19] != b'.' || !bytes[20..23].iter().all(u8::is_ascii_digit)))
    {
        return false;
    }
    let number = |start: usize, end: usize| {
        let part = &value[start..end];
        if part.bytes().all(|byte| byte.is_ascii_digit()) {
            part.parse::<u32>().ok()
        } else {
            None
        }
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(0, 4),
        number(5, 7),
        number(8, 10),
        number(11, 13),
        number(14, 16),
        number(17, 19),
    ) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day) && hour < 24 && minute < 60 && second < 60
}

fn valid_status(message: &str) -> bool {
    if message.len() > 180 {
        return false;
    }
    if matches!(
        message,
        "Checking GitHub connection..."
            | "Connecting to GitHub..."
            | "GitHub installation list incomplete."
            | "Select a GitHub account in Settings."
            | "No accessible GitHub App installation."
            | "No accessible repositories."
            | "Some selected GitHub repositories are unavailable."
            | "GitHub authorization unavailable. Reconnect in Settings."
            | "GitHub access denied. Check installation permissions."
            | "GitHub resource inaccessible to this installation."
            | "GitHub network unavailable. Monitoring will retry."
            | "Some GitHub data is partial or incomplete."
            | "GitHub Actions data unavailable."
            | "Runner inventory access denied; authorized Actions jobs remain visible."
    ) || message == RATE_LIMIT
    {
        return true;
    }
    message
        .strip_prefix(RATE_LIMIT)
        .and_then(|suffix| suffix.strip_prefix(" Retry after: "))
        .is_some_and(|deadline| deadline.len() == 24 && utc(deadline))
}

fn fields(
    input: &Value,
    allowed: &[&str],
    validate: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let source = input.as_object().ok_or_else(invalid_summary)?;
    let mut result = Map::new();
    for &name in allowed {
        if let Some(value) = source.get(name) {
            if !validate(value) {
                return Err(invalid_summary());
            }
            result.insert(name.to_owned(), value.clone());
        }
    }
    Ok(Value::Object(result))
}

/// Reconstruct, rather than clone, the presentation from its known consumers.
/// Live collection, authorization and notification state never use this cache.
fn project_summary(input: &Value) -> Result<Value, String> {
    if serde_json::to_vec(input).map_or(true, |body| body.len() > MAX_SUMMARY_BYTES) {
        return Err("Monitor summary exceeds memory limit.".into());
    }
    let source = input.as_object().ok_or_else(invalid_summary)?;
    let mut output = Map::new();
    output.insert(
        "counts".into(),
        fields(
            source.get("counts").ok_or_else(invalid_summary)?,
            &[
                "busy",
                "idle",
                "offline",
                "running",
                "queued",
                "waiting",
                "runningGitHubHosted",
            ],
            count,
        )?,
    );
    output.insert(
        "coverage".into(),
        fields(
            source.get("coverage").ok_or_else(invalid_summary)?,
            &["runners", "jobs"],
            Value::is_boolean,
        )?,
    );
    for key in ["checkedAt", "checkedAtRunners", "checkedAtTasks"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() && !value.as_str().is_some_and(utc) {
                return Err(invalid_summary());
            }
            output.insert(key.into(), value.clone());
        }
    }
    for key in ["staleRunners", "staleTasks"] {
        if let Some(value) = source.get(key) {
            if !value.is_boolean() {
                return Err(invalid_summary());
            }
            output.insert(key.into(), value.clone());
        }
    }
    if let Some(scope) = source.get("scope") {
        let owner = scope
            .get("organization")
            .and_then(Value::as_str)
            .filter(|value| crate::github_api::valid_name(value))
            .ok_or_else(invalid_summary)?;
        output.insert("scope".into(), json!({ "organization": owner }));
    }
    if let Some(runners) = source.get("runners") {
        let mut projected = Vec::new();
        for runner in runners.as_array().ok_or_else(invalid_summary)? {
            let id = runner
                .get("id")
                .and_then(Value::as_u64)
                .filter(|id| (1..=MAX_SAFE_INTEGER).contains(id))
                .ok_or_else(invalid_summary)?;
            let name = runner
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| name.len() <= 1024 && !name.chars().any(char::is_control))
                .ok_or_else(invalid_summary)?;
            projected.push(json!({ "id": id, "name": name }));
        }
        output.insert("runners".into(), Value::Array(projected));
    }
    if let Some(jobs) = source.get("runningJobs") {
        let mut projected = Vec::new();
        for job in jobs.as_array().ok_or_else(invalid_summary)? {
            projected.push(fields(job, &["runner_id"], count)?);
        }
        output.insert("runningJobs".into(), Value::Array(projected));
    }
    Ok(Value::Object(output))
}

impl MonitorCache {
    fn replace(
        &self,
        connected: bool,
        runner_state: Option<Value>,
        message: Option<String>,
    ) -> Result<(), String> {
        let runner_state = runner_state.as_ref().map(project_summary).transpose()?;
        if message.as_deref().is_some_and(|value| !valid_status(value)) {
            return Err("Invalid monitor status.".into());
        }
        let mut cached = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cached.connected = connected;
        cached.runner_state = if connected { runner_state } else { None };
        cached.message = message;
        Ok(())
    }

    pub fn read(&self) -> (bool, Option<Value>, Option<String>) {
        let current = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            current.connected,
            current.runner_state.clone(),
            current.message.clone(),
        )
    }
}

/// Non-secret, in-memory status for the compact card. Never scans Git.
#[derive(Serialize)]
pub struct MonitorPresentation {
    connected: bool,
    runner_state: Option<Value>,
    monitor_message: Option<String>,
}

#[tauri::command]
pub fn github_monitor_snapshot(app: AppHandle) -> MonitorPresentation {
    let (connected, runner_state, monitor_message) = app.state::<MonitorCache>().read();
    MonitorPresentation {
        connected,
        runner_state,
        monitor_message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_status_is_unknown_until_wallet_verification() {
        let (connected, runner_state, message) = MonitorCache::default().read();
        assert!(!connected);
        assert!(runner_state.is_none());
        assert_eq!(message.as_deref(), Some("Checking GitHub connection..."));
    }

    #[test]
    fn nested_extras_are_discarded_and_needed_display_fields_survive() {
        let cache = MonitorCache::default();
        let value = json!({
            "counts": { "running": 2, "queued": 1, "waiting": 3, "example_canary": "discard" },
            "coverage": { "jobs": true, "runners": true, "extra": ["discard"] },
            "scope": { "organization": "fixture", "repositories": ["fixture/a"] },
            "runners": [{ "id": 7, "name": "Fixture", "extra": "discard" }],
            "runningJobs": [{ "runner_id": 7, "extra": { "nested": "discard" } }],
            "checkedAtRunners": null,
            "checkedAtTasks": "2026-02-28T12:00:00.000Z",
            "staleTasks": true,
            "extra": "discard"
        });
        cache.replace(true, Some(value), None).unwrap();
        let expected = json!({
            "counts": { "running": 2, "queued": 1, "waiting": 3 },
            "coverage": { "jobs": true, "runners": true },
            "scope": { "organization": "fixture" },
            "runners": [{ "id": 7, "name": "Fixture" }],
            "runningJobs": [{ "runner_id": 7 }],
            "checkedAtRunners": null,
            "checkedAtTasks": "2026-02-28T12:00:00.000Z",
            "staleTasks": true
        });
        assert_eq!(cache.read(), (true, Some(expected.clone()), None));
        let (_, mut copy, _) = cache.read();
        copy.as_mut().unwrap()["counts"]["running"] = json!(99);
        assert_eq!(cache.read(), (true, Some(expected), None));
        cache.replace(false, None, None).unwrap();
        assert_eq!(cache.read(), (false, None, None));
    }

    #[test]
    fn malformed_known_values_never_mutate_cache_or_echo_input() {
        let cache = MonitorCache::default();
        let valid = json!({"counts": {"running": 1}, "coverage": {"jobs": true}});
        cache.replace(true, Some(valid.clone()), None).unwrap();
        for invalid in [
            json!({"counts": [], "coverage": {}}),
            json!({"counts": {}, "coverage": null}),
            json!({"counts": {"running": -1}, "coverage": {}}),
            json!({"counts": {"queued": 9_007_199_254_740_992_u64}, "coverage": {}}),
            json!({"counts": {}, "coverage": {"jobs": "example_canary"}}),
            json!({"counts": {}, "coverage": {}, "scope": {"organization": "a/b"}}),
            json!({"counts": {}, "coverage": {}, "runners": [{"id": 1, "name": 2}]}),
            json!({"counts": {}, "coverage": {}, "runningJobs": [{"runner_id": {}}]}),
            json!({"counts": {}, "coverage": {}, "checkedAtTasks": "2026-02-30T12:00:00Z"}),
            json!({"counts": {}, "coverage": {}, "staleRunners": 1}),
        ] {
            assert_eq!(
                cache.replace(true, Some(invalid), None).unwrap_err(),
                "Invalid monitor summary."
            );
            assert_eq!(cache.read(), (true, Some(valid.clone()), None));
        }
        assert_eq!(
            cache
                .replace(true, None, Some("example_canary".into()))
                .unwrap_err(),
            "Invalid monitor status."
        );
        assert_eq!(cache.read(), (true, Some(valid), None));
    }

    #[test]
    fn retry_deadline_and_input_size_boundaries_are_validated() {
        let cache = MonitorCache::default();
        let status = format!("{RATE_LIMIT} Retry after: 2026-12-11T08:00:00.000Z");
        cache.replace(true, None, Some(status.clone())).unwrap();
        assert_eq!(cache.read(), (true, None, Some(status)));
        assert!(!valid_status(&format!("{RATE_LIMIT} Retry after: extra")));
        assert!(!valid_status(&format!("{RATE_LIMIT}\\n")));
        assert!(utc("2028-02-29T23:59:59Z"));
        assert!(!utc("2026-02-29T00:00:00Z"));

        let empty = json!({"counts": {}, "coverage": {}, "extra": ""});
        let base_len = serde_json::to_vec(&empty).unwrap().len();
        let mut value = empty;
        value["extra"] = json!("x".repeat(MAX_SUMMARY_BYTES - base_len));
        assert!(cache.replace(true, Some(value.clone()), None).is_ok());
        value["extra"] = json!("x".repeat(MAX_SUMMARY_BYTES - base_len + 1));
        assert_eq!(
            cache.replace(true, Some(value), None).unwrap_err(),
            "Monitor summary exceeds memory limit."
        );
        assert_eq!(
            cache.read(),
            (true, Some(json!({"counts": {}, "coverage": {}})), None)
        );
    }

    #[test]
    fn concurrent_publication_and_reads_never_mix_snapshots() {
        let cache = MonitorCache::default();
        std::thread::scope(|scope| {
            let cache = &cache;
            let writer = scope.spawn(move || {
                for _ in 0..100 {
                    let value = json!({
                        "counts": {"running": 1}, "coverage": {"jobs": true}
                    });
                    cache.replace(true, Some(value), None).unwrap();
                    cache.replace(false, None, None).unwrap();
                }
            });
            for _ in 0..200 {
                let (connected, value, _) = cache.read();
                assert_eq!(connected, value.is_some());
                if let Some(value) = value {
                    assert_eq!(value["counts"]["running"], 1);
                    assert_eq!(value["coverage"]["jobs"], true);
                }
            }
            writer.join().unwrap();
        });
        assert_eq!(cache.read(), (false, None, None));
    }

    #[test]
    fn monitor_projection_uses_only_expected_fields() {
        let projected = serde_json::to_value(MonitorPresentation {
            connected: true,
            runner_state: None,
            monitor_message: None,
        })
        .unwrap();
        let object = projected.as_object().unwrap();
        assert_eq!(object.len(), 3);
        assert_eq!(projected["connected"], true);
        assert!(projected.get("runner_state").is_some());
        assert!(projected.get("monitor_message").is_some());
    }
}

/// Only the main window publishes presentation data. Unknown properties are
/// discarded before the shared cache is updated; invalid known values reject.
#[tauri::command]
pub fn github_monitor_publish(
    app: AppHandle,
    window: tauri::WebviewWindow,
    connected: bool,
    runner_state: Option<Value>,
    message: Option<String>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Monitor publication unavailable.".into());
    }
    app.state::<MonitorCache>()
        .replace(connected, runner_state, message)?;
    let _ = app.emit("repoticker-monitor-updated", ());
    Ok(())
}
