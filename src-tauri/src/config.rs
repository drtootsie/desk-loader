use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalConfig {
    pub distro: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeConfig {
    pub port: u16,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub url: String,
    pub hotkey: Option<String>,
    #[serde(default)]
    pub auto_launch: bool,
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    Full,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Placement {
    pub app: String,
    pub monitor: usize,
    pub zone: Zone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorProfile {
    #[serde(default = "default_true")]
    pub respect_portrait: bool,
    pub placements: Vec<Placement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrashConfig {
    #[serde(default)]
    pub auto_submit: bool,
    #[serde(default = "default_github_repo")]
    pub github_repo: String,
    #[serde(default)]
    pub github_token: Option<String>,
    #[serde(default)]
    pub github_token_env: Option<String>,
}

fn default_github_repo() -> String {
    "drtootsie/desk-loader".into()
}

impl Default for CrashConfig {
    fn default() -> Self {
        Self {
            auto_submit: false,
            github_repo: default_github_repo(),
            github_token: None,
            github_token_env: Some("DESK_LOADER_GITHUB_TOKEN".into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum PortEntry {
    Number(u16),
    Named {
        port: u16,
        #[serde(default)]
        label: Option<String>,
    },
}

impl PortEntry {
    pub fn port(&self) -> u16 {
        match self {
            PortEntry::Number(p) => *p,
            PortEntry::Named { port, .. } => *port,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            PortEntry::Number(_) => None,
            PortEntry::Named { label, .. } => label.as_deref().filter(|s| !s.trim().is_empty()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeskConfig {
    pub terminal: TerminalConfig,
    pub bridge: BridgeConfig,
    #[serde(default)]
    pub crash_reporting: CrashConfig,
    #[serde(default = "default_hotkey")]
    pub hotkey: Option<String>,
    #[serde(default = "default_true")]
    pub auto_resnap_on_display_change: bool,
    #[serde(default)]
    pub status_widget_url: Option<String>,
    #[serde(default)]
    pub ports: Vec<PortEntry>,
    #[serde(default)]
    pub repo_roots: Vec<String>,
    #[serde(default)]
    pub repos: Vec<RepoEntry>,
    pub apps: Vec<AppEntry>,
    pub profiles: HashMap<String, MonitorProfile>,
}

fn default_true() -> bool {
    true
}

fn default_hotkey() -> Option<String> {
    Some("Ctrl+Shift+Space".into())
}

impl Default for DeskConfig {
    fn default() -> Self {
        let mut profiles = HashMap::new();

        profiles.insert(
            "single".into(),
            MonitorProfile {
                respect_portrait: true,
                placements: vec![Placement {
                    app: "loader".into(),
                    monitor: 0,
                    zone: Zone::Full,
                }],
            },
        );

        profiles.insert(
            "dual".into(),
            MonitorProfile {
                respect_portrait: true,
                placements: vec![
                    Placement { app: "loader".into(), monitor: 0, zone: Zone::Left },
                    Placement { app: "dashboard".into(), monitor: 0, zone: Zone::Right },
                    Placement { app: "outlook".into(), monitor: 1, zone: Zone::Left },
                    Placement { app: "teams".into(), monitor: 1, zone: Zone::Right },
                    Placement { app: "slack".into(), monitor: 1, zone: Zone::BottomRight },
                ],
            },
        );

        profiles.insert(
            "triple".into(),
            MonitorProfile {
                respect_portrait: true,
                placements: vec![
                    Placement { app: "loader".into(), monitor: 0, zone: Zone::Left },
                    Placement { app: "dashboard".into(), monitor: 0, zone: Zone::Right },
                    Placement { app: "outlook".into(), monitor: 1, zone: Zone::Left },
                    Placement { app: "teams".into(), monitor: 1, zone: Zone::Right },
                    Placement { app: "slack".into(), monitor: 2, zone: Zone::Top },
                    Placement { app: "ytmusic".into(), monitor: 2, zone: Zone::Bottom },
                ],
            },
        );

        Self {
            terminal: TerminalConfig {
                distro: "Ubuntu".into(),
                command: if cfg!(target_os = "windows") {
                    "wsl.exe".into()
                } else {
                    std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into())
                },
                args: if cfg!(target_os = "windows") {
                    vec!["-d".into(), "Ubuntu".into()]
                } else {
                    vec![]
                },
            },
            bridge: BridgeConfig {
                port: 47890,
                enabled: true,
            },
            crash_reporting: CrashConfig::default(),
            hotkey: default_hotkey(),
            auto_resnap_on_display_change: true,
            status_widget_url: None,
            ports: vec![],
            repo_roots: vec![],
            repos: vec![],
            apps: vec![
                AppEntry {
                    id: "outlook".into(),
                    name: "Outlook".into(),
                    url: "https://outlook.office.com/mail/".into(),
                    hotkey: Some("Ctrl+1".into()),
                    auto_launch: true,
                    profile: None,
                },
                AppEntry {
                    id: "teams".into(),
                    name: "Teams".into(),
                    url: "https://teams.microsoft.com/".into(),
                    hotkey: Some("Ctrl+2".into()),
                    auto_launch: true,
                    profile: None,
                },
                AppEntry {
                    id: "slack".into(),
                    name: "Slack".into(),
                    url: "https://app.slack.com/client".into(),
                    hotkey: Some("Ctrl+3".into()),
                    auto_launch: true,
                    profile: None,
                },
                AppEntry {
                    id: "ytmusic".into(),
                    name: "YouTube Music".into(),
                    url: "https://music.youtube.com/".into(),
                    hotkey: Some("Ctrl+4".into()),
                    auto_launch: false,
                    profile: None,
                },
                AppEntry {
                    id: "dashboard".into(),
                    name: "Local Dashboard".into(),
                    url: "http://localhost:5173/".into(),
                    hotkey: Some("Ctrl+5".into()),
                    auto_launch: true,
                    profile: None,
                },
            ],
            profiles,
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    let local = PathBuf::from("desk-loader.toml");
    if local.exists() {
        return Some(local);
    }
    dirs::config_dir().map(|d| d.join("desk-loader").join("config.toml"))
}

pub fn load_config() -> DeskConfig {
    if let Some(path) = config_path() {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str::<DeskConfig>(&raw) {
                return cfg;
            }
        }
    }
    DeskConfig::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_resnap_defaults_to_true() {
        assert!(DeskConfig::default().auto_resnap_on_display_change);
    }

    #[test]
    fn auto_resnap_can_be_disabled_in_toml() {
        let mut cfg = DeskConfig::default();
        cfg.auto_resnap_on_display_change = false;
        let toml_str = toml::to_string(&cfg).expect("serialize default config");
        let parsed: DeskConfig = toml::from_str(&toml_str).expect("deserialize config");
        assert!(!parsed.auto_resnap_on_display_change);
    }

    #[test]
    fn deserializes_mixed_port_entries() {
        let mut cfg = DeskConfig::default();
        let base = toml::to_string(&cfg).expect("serialize default config");
        let without_ports = base
            .lines()
            .filter(|l| !l.starts_with("ports ="))
            .collect::<Vec<_>>()
            .join("\n");
        let raw = format!(
            "ports = [8000, {{ port = 5173, label = \"Vite Dev\" }}, {{ port = 3000, label = \"   \" }}]\n{without_ports}\n"
        );
        cfg = toml::from_str(&raw).expect("parse mixed ports");
        assert_eq!(cfg.ports.len(), 3);
        assert_eq!(cfg.ports[0].port(), 8000);
        assert_eq!(cfg.ports[0].label(), None);
        assert_eq!(cfg.ports[1].port(), 5173);
        assert_eq!(cfg.ports[1].label(), Some("Vite Dev"));
        assert_eq!(cfg.ports[2].port(), 3000);
        assert_eq!(cfg.ports[2].label(), None);
    }

    #[test]
    fn deserializes_repo_roots() {
        let base = toml::to_string(&DeskConfig::default()).expect("serialize default config");
        let without_roots = base
            .lines()
            .filter(|l| !l.starts_with("repo_roots ="))
            .collect::<Vec<_>>()
            .join("\n");
        let raw = format!(
            "repo_roots = [\"~/git\", \"C:\\\\Users\\\\dev\\\\git\", \"\\\\\\\\wsl.localhost\\\\Ubuntu\\\\home\\\\dev\\\\git\"]\n{without_roots}\n"
        );
        let cfg: DeskConfig = toml::from_str(&raw).expect("parse repo_roots");
        assert_eq!(cfg.repo_roots.len(), 3);
        assert_eq!(cfg.repo_roots[0], "~/git");
        assert_eq!(cfg.repo_roots[1], r"C:\Users\dev\git");
        assert_eq!(cfg.repo_roots[2], r"\\wsl.localhost\Ubuntu\home\dev\git");
    }
}
