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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSummary {
    pub active_app: Option<String>,
    pub switches: u64,
    pub deep_work_sec: u64,
    pub comms_sec: u64,
    pub totals: HashMap<String, u64>,
}

struct TrackerInner {
    active_app: Option<String>,
    started_at: Option<Instant>,
    switches: u64,
    totals: HashMap<String, u64>,
    log_path: Option<PathBuf>,
}

pub struct UsageTracker {
    inner: Mutex<TrackerInner>,
}

impl Default for UsageTracker {
    fn default() -> Self {
        let log_path = dirs::data_local_dir().map(|d| d.join("desk-loader").join("usage.jsonl"));
        Self::with_log_path(log_path)
    }
}

impl UsageTracker {
    pub fn with_log_path(log_path: Option<PathBuf>) -> Self {
        Self {
            inner: Mutex::new(TrackerInner {
                active_app: Some("loader".into()),
                started_at: Some(Instant::now()),
                switches: 0,
                totals: HashMap::new(),
                log_path,
            }),
        }
    }

    pub fn record_focus(&self, app_id: &str) {
        let Ok(mut guard) = self.inner.lock() else {
            return;
        };

        let now = Instant::now();
        if let (Some(prev), Some(start)) = (guard.active_app.take(), guard.started_at.take()) {
            let elapsed = now.duration_since(start).as_secs();
            if elapsed >= 1 {
                *guard.totals.entry(prev.clone()).or_insert(0) += elapsed;
                if let Some(path) = &guard.log_path {
                    append_event(path, &prev, elapsed);
                }
            }
            if prev != app_id {
                guard.switches += 1;
            }
        }

        guard.active_app = Some(app_id.to_string());
        guard.started_at = Some(now);
    }

    pub fn summary(&self) -> UsageSummary {
        let Ok(guard) = self.inner.lock() else {
            return UsageSummary {
                active_app: None,
                switches: 0,
                deep_work_sec: 0,
                comms_sec: 0,
                totals: HashMap::new(),
            };
        };

        let mut totals = guard.totals.clone();
        if let (Some(active), Some(start)) = (&guard.active_app, guard.started_at) {
            let live_sec = start.elapsed().as_secs();
            *totals.entry(active.clone()).or_insert(0) += live_sec;
        }

        let mut deep_work_sec = 0;
        let mut comms_sec = 0;
        for (app, secs) in &totals {
            match app.as_str() {
                "loader" | "dashboard" => deep_work_sec += secs,
                "outlook" | "teams" | "slack" => comms_sec += secs,
                _ => {}
            }
        }

        UsageSummary {
            active_app: guard.active_app.clone(),
            switches: guard.switches,
            deep_work_sec,
            comms_sec,
            totals,
        }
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
}
