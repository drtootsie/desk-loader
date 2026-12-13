use crate::usage::UsageSummary;
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, TcpStream};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusWidget {
    pub label: String,
    pub value: String,
    #[serde(default = "default_tone")]
    pub tone: String,
    #[serde(default)]
    pub detail: Option<String>,
}

fn default_tone() -> String {
    "neutral".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct PortStatus {
    pub port: u16,
    pub open: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceHealth {
    pub version: String,
    pub usage: UsageSummary,
    pub wsl_distro: String,
    pub wsl_running: bool,
    pub wsl_uptime: String,
    pub ports: Vec<PortStatus>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub installer_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

pub fn fetch_widget(url: &str) -> Result<StatusWidget, String> {
    let resp = ureq::get(url)
        .timeout(Duration::from_secs(3))
        .set("Accept", "application/json")
        .call()
        .map_err(|e| format!("status widget request failed: {e}"))?;

    resp.into_json::<StatusWidget>()
        .map_err(|e| format!("invalid status widget JSON: {e}"))
}

pub fn probe_ports(ports: &[u16]) -> Vec<PortStatus> {
    ports
        .iter()
        .map(|&port| {
            let addr: SocketAddr = ([127, 0, 0, 1], port).into();
            let open = TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok();
            PortStatus { port, open }
        })
        .collect()
}

pub fn probe_workspace_health(distro: &str, ports: &[u16], usage: UsageSummary) -> WorkspaceHealth {
    let (wsl_running, wsl_uptime) = if cfg!(target_os = "windows") {
        match Command::new("wsl.exe")
            .args(["-d", distro, "--", "uptime", "-p"])
            .output()
        {
            Ok(out) if out.status.success() => (
                true,
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            ),
            _ => (false, "unavailable".into()),
        }
    } else {
        match Command::new("uptime").arg("-p").output() {
            Ok(out) if out.status.success() => (
                true,
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
            ),
            _ => (true, "local shell".into()),
        }
    };

    WorkspaceHealth {
        version: env!("CARGO_PKG_VERSION").to_string(),
        usage,
        wsl_distro: distro.to_string(),
        wsl_running,
        wsl_uptime,
        ports: probe_ports(ports),
    }
}

pub fn is_newer_version(current: &str, latest_tag: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim_start_matches('v')
            .split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let c = parse(current);
    let l = parse(latest_tag);
    l > c
}

pub fn check_github_release(current_version: &str) -> Result<UpdateInfo, String> {
    let resp = ureq::get("https://api.github.com/repos/drtootsie/desk-loader/releases/latest")
        .timeout(Duration::from_secs(5))
        .set("User-Agent", "desk-loader")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("GitHub release check failed: {e}"))?;

    let rel: GithubRelease = resp
        .into_json()
        .map_err(|e| format!("invalid release JSON: {e}"))?;

    let latest = rel.tag_name.trim_start_matches('v').to_string();
    let installer_url = rel
        .assets
        .iter()
        .find(|a| a.name.ends_with(".msi") || a.name.ends_with("-setup.exe"))
        .map(|a| a.browser_download_url.clone());

    Ok(UpdateInfo {
        current_version: current_version.to_string(),
        latest_version: latest.clone(),
        update_available: is_newer_version(current_version, &latest),
        release_url: rel.html_url,
        installer_url,
    })
}

#[cfg(test)]
mod tests {
    use super::{is_newer_version, probe_ports};
    use std::net::TcpListener;

    #[test]
    fn compares_semver_tags() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn probes_local_ports() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let open_port = listener.local_addr().unwrap().port();
        let closed_listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let results = probe_ports(&[open_port, closed_port]);
        assert_eq!(results.len(), 2);
        assert!(results[0].open);
        assert!(!results[1].open);
    }
}
