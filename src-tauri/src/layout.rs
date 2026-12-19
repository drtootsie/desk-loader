use crate::config::{DeskConfig, MonitorProfile, Placement, Zone};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MonitorRect {
    pub index: usize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub is_portrait: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowBounds {
    pub app: String,
    pub monitor_index: usize,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Select the best profile name for the current number of connected monitors.
pub fn select_profile_name(monitor_count: usize, cfg: &DeskConfig) -> &'static str {
    match monitor_count {
        0 | 1 => "single",
        2 => {
            if cfg.profiles.contains_key("dual") {
                "dual"
            } else {
                "single"
            }
        }
        _ => {
            if cfg.profiles.contains_key("triple") {
                "triple"
            } else if cfg.profiles.contains_key("dual") {
                "dual"
            } else {
                "single"
            }
        }
    }
}

/// Convert left/right splits into top/bottom stacks on portrait monitors so tall displays stay readable.
fn adapt_zone_for_orientation(zone: &Zone, is_portrait: bool, respect_portrait: bool) -> Zone {
    if !is_portrait || !respect_portrait {
        return zone.clone();
    }
    match zone {
        Zone::Left => Zone::Top,
        Zone::Right => Zone::Bottom,
        other => other.clone(),
    }
}

pub fn zone_to_rect(mon: &MonitorRect, zone: &Zone) -> (i32, i32, u32, u32) {
    let hw = mon.width / 2;
    let hh = mon.height / 2;
    match zone {
        Zone::Full => (mon.x, mon.y, mon.width, mon.height),
        Zone::Left => (mon.x, mon.y, hw, mon.height),
        Zone::Right => (mon.x + hw as i32, mon.y, mon.width - hw, mon.height),
        Zone::Top => (mon.x, mon.y, mon.width, hh),
        Zone::Bottom => (mon.x, mon.y + hh as i32, mon.width, mon.height - hh),
        Zone::TopLeft => (mon.x, mon.y, hw, hh),
        Zone::TopRight => (mon.x + hw as i32, mon.y, mon.width - hw, hh),
        Zone::BottomLeft => (mon.x, mon.y + hh as i32, hw, mon.height - hh),
        Zone::BottomRight => (
            mon.x + hw as i32,
            mon.y + hh as i32,
            mon.width - hw,
            mon.height - hh,
        ),
    }
}

/// Compute exact window bounds for a profile across any monitor topology (1, 2, 3+ monitors, mixed portrait/landscape).
pub fn resolve_layout(monitors: &[MonitorRect], cfg: &DeskConfig) -> (String, Vec<WindowBounds>) {
    if monitors.is_empty() {
        return ("single".into(), vec![]);
    }

    let profile_name = select_profile_name(monitors.len(), cfg).to_string();
    let profile: &MonitorProfile = match cfg.profiles.get(&profile_name) {
        Some(p) => p,
        None => return (profile_name, vec![]),
    };

    let bounds = profile
        .placements
        .iter()
        .map(|p: &Placement| {
            let mon_idx = p.monitor.min(monitors.len() - 1);
            let mon = &monitors[mon_idx];
            let effective_zone =
                adapt_zone_for_orientation(&p.zone, mon.is_portrait, profile.respect_portrait);
            let (x, y, width, height) = zone_to_rect(mon, &effective_zone);
            WindowBounds {
                app: p.app.clone(),
                monitor_index: mon_idx,
                x,
                y,
                width,
                height,
            }
        })
        .collect();

    (profile_name, bounds)
}

/// Build a deterministic fingerprint of the current monitor topology so display
/// additions, removals, moves, resolution changes, and DPI scale changes are detected.
pub fn topology_fingerprint(monitors: &[MonitorRect]) -> String {
    monitors
        .iter()
        .map(|m| {
            let scale_pct = (m.scale_factor * 100.0).round() as i64;
            format!(
                "{}:{}:{},{}:{}x{}@{}[{}]",
                m.index,
                m.name,
                m.x,
                m.y,
                m.width,
                m.height,
                scale_pct,
                if m.is_portrait { "P" } else { "L" }
            )
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Debounces transient monitor topology changes (such as docking/undocking) so
/// `apply_layout(false)` runs once after the display configuration settles.
#[derive(Debug, Clone)]
pub struct TopologyDebouncer {
    debounce: Duration,
    last_fingerprint: Option<String>,
    pending_fingerprint: Option<String>,
    pending_since: Option<Instant>,
}

impl TopologyDebouncer {
    pub fn new(debounce: Duration) -> Self {
        Self {
            debounce,
            last_fingerprint: None,
            pending_fingerprint: None,
            pending_since: None,
        }
    }

    /// Observe the current monitor topology fingerprint at `now`.
    /// Returns `Some(fingerprint)` once when a new topology has remained stable
    /// for at least `self.debounce` after the initial baseline is recorded.
    pub fn observe(&mut self, fingerprint: String, now: Instant) -> Option<String> {
        let Some(last) = self.last_fingerprint.as_ref() else {
            self.last_fingerprint = Some(fingerprint);
            return None;
        };

        if last == &fingerprint {
            self.pending_fingerprint = None;
            self.pending_since = None;
            return None;
        }

        if self.pending_fingerprint.as_ref() != Some(&fingerprint) {
            self.pending_fingerprint = Some(fingerprint);
            self.pending_since = Some(now);
            return None;
        }

        if self
            .pending_since
            .is_some_and(|since| now.duration_since(since) >= self.debounce)
        {
            let settled = self.pending_fingerprint.take()?;
            self.pending_since = None;
            self.last_fingerprint = Some(settled.clone());
            return Some(settled);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(index: usize, x: i32, width: u32, height: u32) -> MonitorRect {
        MonitorRect {
            index,
            name: format!("Monitor-{index}"),
            x,
            y: 0,
            width,
            height,
            scale_factor: 1.0,
            is_portrait: height > width,
        }
    }

    #[test]
    fn selects_profile_by_monitor_count() {
        let cfg = DeskConfig::default();
        assert_eq!(select_profile_name(1, &cfg), "single");
        assert_eq!(select_profile_name(2, &cfg), "dual");
        assert_eq!(select_profile_name(3, &cfg), "triple");
        assert_eq!(select_profile_name(4, &cfg), "triple");
    }

    #[test]
    fn portrait_monitor_converts_left_right_to_top_bottom() {
        let cfg = DeskConfig::default();
        let monitors = vec![
            mon(0, 0, 1920, 1080),
            mon(1, 1920, 1080, 1920), // portrait monitor
        ];
        let (profile, bounds) = resolve_layout(&monitors, &cfg);
        assert_eq!(profile, "dual");
        let outlook = bounds.iter().find(|b| b.app == "outlook").unwrap();
        let teams = bounds.iter().find(|b| b.app == "teams").unwrap();
        assert_eq!(outlook.width, 1080);
        assert_eq!(outlook.height, 960);
        assert_eq!(teams.y, 960);
        assert_eq!(teams.height, 960);
    }

    #[test]
    fn triple_monitor_places_all_configured_apps() {
        let cfg = DeskConfig::default();
        let monitors = vec![
            mon(0, 0, 2560, 1440),
            mon(1, 2560, 1920, 1080),
            mon(2, 4480, 1920, 1080),
        ];
        let (profile, bounds) = resolve_layout(&monitors, &cfg);
        assert_eq!(profile, "triple");
        assert_eq!(bounds.len(), 6);
        let yt = bounds.iter().find(|b| b.app == "ytmusic").unwrap();
        assert_eq!(yt.monitor_index, 2);
        assert_eq!(yt.x, 4480);
        assert_eq!(yt.y, 540);
    }

    #[test]
    fn topology_fingerprint_detects_count_position_size_and_scale_changes() {
        let single = vec![mon(0, 0, 1920, 1080)];
        let dual = vec![mon(0, 0, 1920, 1080), mon(1, 1920, 1920, 1080)];
        let mut scaled = single.clone();
        scaled[0].scale_factor = 1.5;

        let fp_single = topology_fingerprint(&single);
        assert_eq!(fp_single, topology_fingerprint(&single));
        assert_ne!(fp_single, topology_fingerprint(&dual));
        assert_ne!(fp_single, topology_fingerprint(&scaled));
    }

    #[test]
    fn topology_debouncer_ignores_initial_baseline_and_unchanged_polls() {
        let t0 = Instant::now();
        let mut debouncer = TopologyDebouncer::new(Duration::from_millis(1500));
        let fp = topology_fingerprint(&[mon(0, 0, 1920, 1080)]);

        assert_eq!(debouncer.observe(fp.clone(), t0), None);
        assert_eq!(
            debouncer.observe(fp, t0 + Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn topology_debouncer_waits_for_debounce_and_fires_once() {
        let t0 = Instant::now();
        let mut debouncer = TopologyDebouncer::new(Duration::from_millis(1500));
        let single = topology_fingerprint(&[mon(0, 0, 1920, 1080)]);
        let dual = topology_fingerprint(&[mon(0, 0, 1920, 1080), mon(1, 1920, 1920, 1080)]);

        assert_eq!(debouncer.observe(single, t0), None);
        assert_eq!(
            debouncer.observe(dual.clone(), t0 + Duration::from_secs(1)),
            None
        );
        assert_eq!(
            debouncer.observe(dual.clone(), t0 + Duration::from_millis(2000)),
            None
        );
        assert_eq!(
            debouncer.observe(dual.clone(), t0 + Duration::from_millis(2500)),
            Some(dual.clone())
        );
        // Subsequent polls with the same settled topology do not re-trigger.
        assert_eq!(
            debouncer.observe(dual, t0 + Duration::from_secs(10)),
            None
        );
    }

    #[test]
    fn topology_debouncer_resets_when_topology_flaps_or_reverts() {
        let t0 = Instant::now();
        let mut debouncer = TopologyDebouncer::new(Duration::from_millis(1500));
        let single = topology_fingerprint(&[mon(0, 0, 1920, 1080)]);
        let dual = topology_fingerprint(&[mon(0, 0, 1920, 1080), mon(1, 1920, 1920, 1080)]);
        let triple = topology_fingerprint(&[
            mon(0, 0, 1920, 1080),
            mon(1, 1920, 1920, 1080),
            mon(2, 3840, 1920, 1080),
        ]);

        assert_eq!(debouncer.observe(single.clone(), t0), None);
        assert_eq!(debouncer.observe(dual, t0 + Duration::from_millis(500)), None);
        // Reverts back to single before debounce expires -> cancels pending change.
        assert_eq!(debouncer.observe(single, t0 + Duration::from_millis(1200)), None);
        // Flaps to triple -> starts a fresh debounce window from t0 + 2000ms.
        assert_eq!(
            debouncer.observe(triple.clone(), t0 + Duration::from_millis(2000)),
            None
        );
        assert_eq!(
            debouncer.observe(triple.clone(), t0 + Duration::from_millis(3000)),
            None
        );
        assert_eq!(
            debouncer.observe(triple.clone(), t0 + Duration::from_millis(3600)),
            Some(triple)
        );
    }
}
