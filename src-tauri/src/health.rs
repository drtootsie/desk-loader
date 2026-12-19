use crate::config::RepoEntry;
use crate::usage::UsageSummary;
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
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
    pub label: Option<String>,
    pub open: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoStatus {
    pub id: String,
    pub name: String,
    pub path: String,
    pub group: Option<String>,
    pub exists: bool,
    pub branch: Option<String>,
    pub spec_count: usize,
    pub tasks_done: usize,
    pub tasks_total: usize,
    pub has_aidlc: bool,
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

pub fn probe_ports(ports: &[crate::config::PortEntry]) -> Vec<PortStatus> {
    ports
        .iter()
        .map(|entry| {
            let port = entry.port();
            let addr: SocketAddr = ([127, 0, 0, 1], port).into();
            let open = TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok();
            PortStatus {
                port,
                label: entry.label().map(|s| s.to_string()),
                open,
            }
        })
        .collect()
}

fn expand_repo_path(raw: &str, wsl_distro: &str, wsl_home: Option<&str>) -> PathBuf {
    if cfg!(target_os = "windows") {
        if raw.starts_with('/') {
            return wsl_unc_path(wsl_distro, raw);
        }
        if raw == "~" || raw.starts_with("~/") {
            if let Some(home) = wsl_home {
                let rest = raw.strip_prefix("~/").unwrap_or("");
                let linux = if rest.is_empty() {
                    home.to_string()
                } else {
                    format!("{}/{}", home.trim_end_matches('/'), rest)
                };
                return wsl_unc_path(wsl_distro, &linux);
            }
        }
        return PathBuf::from(raw);
    }

    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

fn wsl_unc_path(distro: &str, linux_path: &str) -> PathBuf {
    let rel = linux_path.trim_start_matches('/').replace('/', "\\");
    PathBuf::from(format!(r"\\wsl.localhost\{distro}\{rel}"))
}

fn query_wsl_home(distro: &str) -> Option<String> {
    if !cfg!(target_os = "windows") {
        return None;
    }
    let out = Command::new("wsl.exe")
        .args(["-d", distro, "--", "sh", "-lc", "printf %s \"$HOME\""])
        .output()
        .ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

fn read_git_branch(root: &Path) -> Option<String> {
    let head = fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let trimmed = head.trim();
    if let Some(r) = trimmed.strip_prefix("ref: refs/heads/") {
        Some(r.to_string())
    } else if trimmed.len() >= 7 {
        Some(trimmed[..7].to_string())
    } else {
        None
    }
}

fn count_markdown_tasks(content: &str) -> (usize, usize) {
    let mut done = 0;
    let mut total = 0;
    for line in content.lines() {
        let t = line.trim_start();
        if t.starts_with("- [x] ") || t.starts_with("- [X] ") {
            done += 1;
            total += 1;
        } else if t.starts_with("- [ ] ") {
            total += 1;
        }
    }
    (done, total)
}

fn read_kiro_stats(root: &Path) -> (usize, usize, usize, bool) {
    let has_aidlc = root.join(".aidlc").is_dir() || root.join("aidlc-docs").is_dir();
    let specs_dir = root.join(".kiro/specs");
    let mut spec_count = 0;
    let mut tasks_done = 0;
    let mut tasks_total = 0;

    if let Ok(entries) = fs::read_dir(&specs_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                spec_count += 1;
                if let Ok(tasks_md) = fs::read_to_string(p.join("tasks.md")) {
                    let (d, t) = count_markdown_tasks(&tasks_md);
                    tasks_done += d;
                    tasks_total += t;
                }
            }
        }
    }

    (spec_count, tasks_done, tasks_total, has_aidlc)
}

pub fn inspect_repos(repos: &[RepoEntry], wsl_distro: &str) -> Vec<RepoStatus> {
    inspect_repos_with_roots(repos, &[], wsl_distro)
}

/// Merge explicitly configured `repos` with 1-level child repositories discovered under `repo_roots`,
/// deduplicating by canonicalized path while preserving explicit `[[repos]]` metadata.
pub fn discover_repos(
    repos: &[RepoEntry],
    repo_roots: &[String],
    wsl_distro: &str,
) -> Vec<RepoEntry> {
    let needs_wsl_home = cfg!(target_os = "windows")
        && (repos.iter().any(|r| r.path == "~" || r.path.starts_with("~/"))
            || repo_roots
                .iter()
                .any(|r| r == "~" || r.starts_with("~/")));
    let wsl_home = if needs_wsl_home {
        query_wsl_home(wsl_distro)
    } else {
        None
    };

    let mut combined: Vec<RepoEntry> = repos.to_vec();
    let mut seen_paths: std::collections::HashSet<String> = repos
        .iter()
        .map(|r| {
            let p = expand_repo_path(&r.path, wsl_distro, wsl_home.as_deref());
            fs::canonicalize(&p)
                .unwrap_or(p)
                .to_string_lossy()
                .to_lowercase()
        })
        .collect();

    for root_raw in repo_roots {
        let root_dir = expand_repo_path(root_raw, wsl_distro, wsl_home.as_deref());
        let Ok(entries) = fs::read_dir(&root_dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|de| de.path()))
            .filter(|p| p.is_dir())
            .collect();
        children.sort();

        for child in children {
            let is_repo = child.join(".git").exists()
                || child.join(".kiro").is_dir()
                || child.join(".aidlc").is_dir();
            if !is_repo {
                continue;
            }
            let norm = fs::canonicalize(&child)
                .unwrap_or_else(|_| child.clone())
                .to_string_lossy()
                .to_lowercase();
            if !seen_paths.insert(norm) {
                continue;
            }
            let name = child
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("repo")
                .to_string();
            let raw_child = if root_raw.starts_with('/') || root_raw.starts_with("~/") || root_raw == "~" {
                format!("{}/{}", root_raw.trim_end_matches('/'), name)
            } else {
                child.to_string_lossy().to_string()
            };
            combined.push(RepoEntry {
                id: format!("auto-{name}"),
                name,
                path: raw_child,
                group: Some("Discovered".into()),
            });
        }
    }

    combined
}

/// Inspect explicitly configured `repos` plus 1-level child repositories discovered under `repo_roots`.
pub fn inspect_repos_with_roots(
    repos: &[RepoEntry],
    repo_roots: &[String],
    wsl_distro: &str,
) -> Vec<RepoStatus> {
    let needs_wsl_home = cfg!(target_os = "windows")
        && (repos.iter().any(|r| r.path == "~" || r.path.starts_with("~/"))
            || repo_roots
                .iter()
                .any(|r| r == "~" || r.starts_with("~/")));
    let wsl_home = if needs_wsl_home {
        query_wsl_home(wsl_distro)
    } else {
        None
    };

    let combined = discover_repos(repos, repo_roots, wsl_distro);

    combined
        .iter()
        .map(|repo| {
            let root = expand_repo_path(&repo.path, wsl_distro, wsl_home.as_deref());
            let exists = root.is_dir();
            if !exists {
                return RepoStatus {
                    id: repo.id.clone(),
                    name: repo.name.clone(),
                    path: repo.path.clone(),
                    group: repo.group.clone(),
                    exists: false,
                    branch: None,
                    spec_count: 0,
                    tasks_done: 0,
                    tasks_total: 0,
                    has_aidlc: false,
                };
            }
            let branch = read_git_branch(&root);
            let (spec_count, tasks_done, tasks_total, has_aidlc) = read_kiro_stats(&root);
            RepoStatus {
                id: repo.id.clone(),
                name: repo.name.clone(),
                path: repo.path.clone(),
                group: repo.group.clone(),
                exists: true,
                branch,
                spec_count,
                tasks_done,
                tasks_total,
                has_aidlc,
            }
        })
        .collect()
}

pub fn probe_workspace_health(
    distro: &str,
    ports: &[crate::config::PortEntry],
    usage: UsageSummary,
) -> WorkspaceHealth {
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

pub fn sanitize_crash_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for token in raw.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        if token.starts_with("http://") || token.starts_with("https://") {
            out.push_str("<redacted-url>");
        } else if token.contains("ghp_") || token.contains("github_pat_") {
            out.push_str("<redacted-token>");
        } else if let Some(idx) = token.find(r"C:\Users\").or_else(|| token.find(r"c:\Users\")) {
            let prefix = &token[..idx];
            let after = &token[idx + 9..];
            let rest = after.find('\\').map(|i| &after[i..]).unwrap_or("");
            out.push_str(prefix);
            out.push_str(r"C:\Users\<user>");
            out.push_str(rest);
        } else if let Some(idx) = token.find("/home/") {
            let prefix = &token[..idx];
            let after = &token[idx + 6..];
            let rest = after.find('/').map(|i| &after[i..]).unwrap_or("");
            out.push_str(prefix);
            out.push_str("/home/<user>");
            out.push_str(rest);
        } else {
            out.push_str(token);
        }
    }
    out
}

pub fn last_crash_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("desk-loader").join("last-crash.md"))
}

pub fn write_last_crash(report: &str) {
    if let Some(path) = last_crash_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, report);
    }
}

pub fn read_last_crash() -> Option<String> {
    let path = last_crash_path()?;
    fs::read_to_string(path).ok().filter(|s| !s.trim().is_empty())
}

pub fn clear_last_crash_file() {
    if let Some(path) = last_crash_path() {
        let _ = fs::remove_file(path);
    }
}

pub fn submit_github_issue(repo: &str, token: &str, title: &str, body: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct CreatedIssue {
        html_url: String,
    }

    let url = format!("https://api.github.com/repos/{repo}/issues");
    let resp = ureq::post(&url)
        .timeout(Duration::from_secs(6))
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "desk-loader")
        .send_json(ureq::json!({
            "title": title,
            "body": body,
        }))
        .map_err(|e| format!("GitHub issue submit failed: {e}"))?;

    let created: CreatedIssue = resp
        .into_json()
        .map_err(|e| format!("invalid GitHub issue response: {e}"))?;
    Ok(created.html_url)
}

#[cfg(test)]
mod tests {
    use super::{
        inspect_repos, inspect_repos_with_roots, is_newer_version, probe_ports,
        sanitize_crash_text, wsl_unc_path,
    };
    use crate::config::RepoEntry;
    use std::fs;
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

        let results = probe_ports(&[
            crate::config::PortEntry::Number(open_port),
            crate::config::PortEntry::Named {
                port: closed_port,
                label: Some("Test API".into()),
            },
        ]);
        assert_eq!(results.len(), 2);
        assert!(results[0].open);
        assert_eq!(results[0].label, None);
        assert!(!results[1].open);
        assert_eq!(results[1].label.as_deref(), Some("Test API"));
    }

    #[test]
    fn inspects_kiro_specs_and_git_branch() {
        let tmp = std::env::temp_dir().join(format!("desk-loader-repo-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join(".git")).unwrap();
        fs::write(tmp.join(".git/HEAD"), "ref: refs/heads/feat/aidlc\n").unwrap();
        fs::create_dir_all(tmp.join("aidlc-docs")).unwrap();
        fs::create_dir_all(tmp.join(".kiro/specs/iam-sync")).unwrap();
        fs::write(
            tmp.join(".kiro/specs/iam-sync/tasks.md"),
            "- [x] Design schema\n- [ ] Wire OAuth\n- [X] Add tests\n",
        )
        .unwrap();

        let statuses = inspect_repos(
            &[RepoEntry {
                id: "iam".into(),
                name: "IAM".into(),
                path: tmp.to_string_lossy().into_owned(),
                group: Some("IAM".into()),
            }],
            "Ubuntu",
        );
        assert_eq!(statuses.len(), 1);
        assert!(statuses[0].exists);
        assert_eq!(statuses[0].branch.as_deref(), Some("feat/aidlc"));
        assert_eq!(statuses[0].spec_count, 1);
        assert_eq!(statuses[0].tasks_done, 2);
        assert_eq!(statuses[0].tasks_total, 3);
        assert!(statuses[0].has_aidlc);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn builds_wsl_unc_paths() {
        let unc = wsl_unc_path("Ubuntu", "/home/alice/git/desk-loader");
        assert_eq!(
            unc.to_string_lossy(),
            r"\\wsl.localhost\Ubuntu\home\alice\git\desk-loader"
        );
    }

    #[test]
    fn scrubs_pii_and_tokens_from_crash_text() {
        let raw = r"panic at C:\Users\alice\corp\app.rs /home/bob/secret https://internal.corp/api github_pat_12345";
        let clean = sanitize_crash_text(raw);
        assert!(!clean.contains("alice"));
        assert!(!clean.contains("bob"));
        assert!(!clean.contains("internal.corp"));
        assert!(!clean.contains("github_pat_12345"));
        assert!(clean.contains(r"C:\Users\<user>\corp\app.rs"));
        assert!(clean.contains("/home/<user>/secret"));
        assert!(clean.contains("<redacted-url>"));
        assert!(clean.contains("<redacted-token>"));
    }

    #[test]
    fn discovers_repos_from_roots_and_dedupes_explicit() {
        let tmp = std::env::temp_dir().join(format!("desk-loader-roots-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("alpha/.git")).unwrap();
        fs::write(tmp.join("alpha/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(tmp.join("beta/.kiro/specs/auth")).unwrap();
        fs::create_dir_all(tmp.join("gamma/.aidlc")).unwrap();
        fs::create_dir_all(tmp.join("notes")).unwrap();
        fs::create_dir_all(tmp.join("explicit-one/.git")).unwrap();

        let explicit = vec![RepoEntry {
            id: "custom-one".into(),
            name: "Custom One".into(),
            path: tmp.join("explicit-one").to_string_lossy().into_owned(),
            group: Some("Core".into()),
        }];
        let roots = vec![tmp.to_string_lossy().into_owned()];
        let statuses = inspect_repos_with_roots(&explicit, &roots, "Ubuntu");

        let ids: Vec<&str> = statuses.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["custom-one", "auto-alpha", "auto-beta", "auto-gamma"]);
        assert_eq!(statuses[0].name, "Custom One");
        assert_eq!(statuses[0].group.as_deref(), Some("Core"));
        assert_eq!(statuses[1].branch.as_deref(), Some("main"));
        assert_eq!(statuses[2].spec_count, 1);
        assert!(statuses[3].has_aidlc);

        let _ = fs::remove_dir_all(&tmp);
    }
}
