use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageEvent {
    pub ts: u64,
    pub app: String,
    pub duration_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyUsage {
    pub date: String,
    pub switches: u64,
    pub deep_work_sec: u64,
    pub comms_sec: u64,
    #[serde(default)]
    pub totals: HashMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSummary {
    pub active_app: Option<String>,
    pub switches: u64,
    pub deep_work_sec: u64,
    pub comms_sec: u64,
    pub totals: HashMap<String, u64>,
    #[serde(default)]
    pub today: String,
    #[serde(default)]
    pub daily_history: Vec<DailyUsage>,
}

struct TrackerInner {
    active_app: Option<String>,
    started_at: Option<Instant>,
    switches: u64,
    totals: HashMap<String, u64>,
    log_path: Option<PathBuf>,
    store_path: Option<PathBuf>,
    today: String,
    history: HashMap<String, DailyUsage>,
}

pub struct UsageTracker {
    inner: Mutex<TrackerInner>,
}

fn current_utc_date() -> String {
    let days = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        / 86_400) as i64;
    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}")
}

fn compute_buckets(totals: &HashMap<String, u64>) -> (u64, u64) {
    let mut deep_work_sec = 0;
    let mut comms_sec = 0;
    for (app, secs) in totals {
        match app.as_str() {
            "loader" | "dashboard" => deep_work_sec += secs,
            "outlook" | "teams" | "slack" => comms_sec += secs,
            _ => {}
        }
    }
    (deep_work_sec, comms_sec)
}

impl Default for UsageTracker {
    fn default() -> Self {
        let base = dirs::data_local_dir().map(|d| d.join("desk-loader"));
        let log_path = base.as_ref().map(|d| d.join("usage.jsonl"));
        let store_path = base.as_ref().map(|d| d.join("usage.json"));
        Self::with_paths(log_path, store_path)
    }
}

impl UsageTracker {
    pub fn with_log_path(log_path: Option<PathBuf>) -> Self {
        Self::with_paths(log_path, None)
    }

    pub fn with_paths(log_path: Option<PathBuf>, store_path: Option<PathBuf>) -> Self {
        let today = current_utc_date();
        let mut history: HashMap<String, DailyUsage> = store_path
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let existing_today = history.get(&today).cloned().unwrap_or_default();
        if !history.contains_key(&today) {
            history.insert(
                today.clone(),
                DailyUsage {
                    date: today.clone(),
                    ..Default::default()
                },
            );
        }

        Self {
            inner: Mutex::new(TrackerInner {
                active_app: Some("loader".into()),
                started_at: Some(Instant::now()),
                switches: existing_today.switches,
                totals: existing_today.totals,
                log_path,
                store_path,
                today,
                history,
            }),
        }
    }

    pub fn record_focus(&self, app_id: &str) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };

        let today = current_utc_date();
        if guard.today != today {
            guard.today = today.clone();
            guard.switches = 0;
            guard.totals.clear();
        }

        let now = Instant::now();
        let mut dirty = false;
        if let (Some(prev), Some(start)) = (guard.active_app.take(), guard.started_at.take()) {
            let elapsed = now.duration_since(start).as_secs();
            if elapsed >= 1 {
                *guard.totals.entry(prev.clone()).or_insert(0) += elapsed;
                if let Some(path) = &guard.log_path {
                    append_event(path, &prev, elapsed);
                }
                dirty = true;
            }
            if prev != app_id {
                guard.switches += 1;
                dirty = true;
            }
        }

        guard.active_app = Some(app_id.to_string());
        guard.started_at = Some(now);

        if dirty {
            let (deep_work_sec, comms_sec) = compute_buckets(&guard.totals);
            let today = guard.today.clone();
            let snapshot = DailyUsage {
                date: today.clone(),
                switches: guard.switches,
                deep_work_sec,
                comms_sec,
                totals: guard.totals.clone(),
            };
            guard.history.insert(today, snapshot);
            if let Some(store_path) = &guard.store_path {
                save_daily_store(store_path, &guard.history);
            }
        }
    }

    pub fn summary(&self) -> UsageSummary {
        let Ok(guard) = self.inner.lock() else {
            return UsageSummary {
                active_app: None,
                switches: 0,
                deep_work_sec: 0,
                comms_sec: 0,
                totals: HashMap::new(),
                today: current_utc_date(),
                daily_history: vec![],
            };
        };

        let mut totals = guard.totals.clone();
        if let (Some(active), Some(start)) = (&guard.active_app, guard.started_at) {
            let live_sec = start.elapsed().as_secs();
            *totals.entry(active.clone()).or_insert(0) += live_sec;
        }

        let (deep_work_sec, comms_sec) = compute_buckets(&totals);
        let mut daily_history: Vec<DailyUsage> = guard.history.values().cloned().collect();
        daily_history.sort_by(|a, b| b.date.cmp(&a.date));
        daily_history.truncate(14);

        UsageSummary {
            active_app: guard.active_app.clone(),
            switches: guard.switches,
            deep_work_sec,
            comms_sec,
            totals,
            today: guard.today.clone(),
            daily_history,
        }
    }
}

fn save_daily_store(path: &PathBuf, history: &HashMap<String, DailyUsage>) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(history) {
        let _ = fs::write(path, json);
    }
}

fn append_event(path: &PathBuf, app: &str, duration_sec: u64) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let ev = UsageEvent {
        ts,
        app: app.to_string(),
        duration_sec,
    };
    if let Ok(line) = serde_json::to_string(&ev) {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_switches_and_deep_work_vs_comms() {
        let tracker = UsageTracker::with_log_path(None);
        tracker.record_focus("teams");
        tracker.record_focus("loader");
        let s = tracker.summary();
        assert_eq!(s.switches, 2);
        assert_eq!(s.active_app.as_deref(), Some("loader"));
    }

    #[test]
    fn persists_daily_usage_across_restarts() {
        let temp_dir = std::env::temp_dir().join(format!(
            "desk-loader-usage-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store_path = temp_dir.join("usage.json");
        {
            let t1 = UsageTracker::with_paths(None, Some(store_path.clone()));
            t1.record_focus("teams");
            assert_eq!(t1.summary().switches, 1);
        }
        let t2 = UsageTracker::with_paths(None, Some(store_path.clone()));
        assert_eq!(t2.summary().switches, 1);
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
