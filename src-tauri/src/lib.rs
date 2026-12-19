pub mod bridge;
pub mod config;
pub mod health;
pub mod layout;
pub mod pty;
pub mod usage;

use config::{load_config, DeskConfig};
use layout::{resolve_layout, topology_fingerprint, MonitorRect, TopologyDebouncer, WindowBounds};
use pty::PtyManager;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Position, Size, State, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;
use url::Url;
use usage::{UsageSummary, UsageTracker};

pub struct AppState {
    pub config: Mutex<DeskConfig>,
    pub pty: PtyManager,
    pub usage: UsageTracker,
}

fn sso_data_dir(profile: Option<&str>) -> Option<PathBuf> {
    let base = dirs::data_local_dir()?.join("desk-loader");
    let clean: String = profile
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if clean.is_empty() || clean == "default" {
        Some(base.join("webview-sso"))
    } else {
        Some(base.join("webview2-profiles").join(clean))
    }
}

pub fn collect_monitors(app: &AppHandle) -> Vec<MonitorRect> {
    app.available_monitors()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(index, m)| {
            let pos = m.position();
            let size = m.size();
            let scale = m.scale_factor();
            let w = (size.width as f64 / scale).round() as u32;
            let h = (size.height as f64 / scale).round() as u32;
            MonitorRect {
                index,
                name: m.name().cloned().unwrap_or_else(|| format!("Display {}", index + 1)),
                x: (pos.x as f64 / scale).round() as i32,
                y: (pos.y as f64 / scale).round() as i32,
                width: w,
                height: h,
                scale_factor: scale,
                is_portrait: h > w,
            }
        })
        .collect()
}

pub fn open_url_window(
    app: &AppHandle,
    label: &str,
    title: &str,
    raw_url: &str,
    bounds: Option<&WindowBounds>,
) -> Result<(), String> {
    open_url_window_with_profile(app, label, title, raw_url, bounds, None)
}

pub fn open_url_window_with_profile(
    app: &AppHandle,
    label: &str,
    title: &str,
    raw_url: &str,
    bounds: Option<&WindowBounds>,
    profile: Option<&str>,
) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(label) {
        if let Some(b) = bounds {
            let _ = existing.set_position(Position::Logical(LogicalPosition::new(b.x as f64, b.y as f64)));
            let _ = existing.set_size(Size::Logical(LogicalSize::new(b.width as f64, b.height as f64)));
        }
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    let parsed: Url = raw_url
        .parse()
        .map_err(|e| format!("invalid url '{raw_url}': {e}"))?;

    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(parsed))
        .title(title)
        .resizable(true);

    if let Some(dir) = sso_data_dir(profile) {
        let _ = std::fs::create_dir_all(&dir);
        builder = builder.data_directory(dir);
    }

    if let Some(b) = bounds {
        builder = builder
            .position(b.x as f64, b.y as f64)
            .inner_size(b.width as f64, b.height as f64);
    } else {
        builder = builder.inner_size(1200.0, 820.0);
    }

    builder
        .build()
        .map_err(|e| format!("failed to build window '{label}': {e}"))?;
    Ok(())
}

#[tauri::command]
fn get_config(state: State<AppState>) -> Result<DeskConfig, String> {
    state.config.lock().map(|c| c.clone()).map_err(|e| e.to_string())
}

#[tauri::command]
fn reload_config(state: State<AppState>) -> Result<DeskConfig, String> {
    let fresh = load_config();
    let mut guard = state.config.lock().map_err(|e| e.to_string())?;
    *guard = fresh.clone();
    Ok(fresh)
}

#[tauri::command]
fn get_monitors(app: AppHandle) -> Vec<MonitorRect> {
    collect_monitors(&app)
}

#[tauri::command]
fn preview_layout(app: AppHandle, state: State<AppState>) -> Result<(String, Vec<WindowBounds>), String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    let monitors = collect_monitors(&app);
    Ok(resolve_layout(&monitors, &cfg))
}

pub fn apply_layout_with_config(
    app: &AppHandle,
    cfg: &DeskConfig,
    launch_missing: bool,
) -> Result<String, String> {
    let monitors = collect_monitors(app);
    let (profile_name, placements) = resolve_layout(&monitors, cfg);

    for b in &placements {
        if b.app == "loader" {
            if let Some(loader) = app.get_webview_window("loader") {
                let _ = loader.set_position(Position::Logical(LogicalPosition::new(b.x as f64, b.y as f64)));
                let _ = loader.set_size(Size::Logical(LogicalSize::new(b.width as f64, b.height as f64)));
            }
            continue;
        }

        if let Some(app_cfg) = cfg.apps.iter().find(|a| a.id == b.app) {
            if launch_missing || app.get_webview_window(&app_cfg.id).is_some() {
                open_url_window_with_profile(
                    app,
                    &app_cfg.id,
                    &app_cfg.name,
                    &app_cfg.url,
                    Some(b),
                    app_cfg.profile.as_deref(),
                )?;
            }
        }
    }

    Ok(profile_name)
}

#[tauri::command]
fn apply_layout(app: AppHandle, state: State<AppState>, launch_missing: bool) -> Result<String, String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    apply_layout_with_config(&app, &cfg, launch_missing)
}

#[tauri::command]
fn launch_app(app: AppHandle, state: State<AppState>, app_id: String) -> Result<(), String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let app_cfg = cfg
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("unknown app '{app_id}'"))?;
    state.usage.record_focus(&app_id);
    let monitors = collect_monitors(&app);
    let (_, placements) = resolve_layout(&monitors, &cfg);
    let bounds = placements.into_iter().find(|b| b.app == app_id);
    open_url_window_with_profile(
        &app,
        &app_cfg.id,
        &app_cfg.name,
        &app_cfg.url,
        bounds.as_ref(),
        app_cfg.profile.as_deref(),
    )
}

#[tauri::command]
fn get_usage_summary(state: State<AppState>) -> UsageSummary {
    state.usage.summary()
}

#[tauri::command]
fn get_workspace_health(state: State<AppState>) -> Result<health::WorkspaceHealth, String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    Ok(health::probe_workspace_health(
        &cfg.terminal.distro,
        &cfg.ports,
        state.usage.summary(),
    ))
}

#[tauri::command]
fn launch_kiro_repo(state: State<AppState>, repo_id_or_path: String) -> Result<(), String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let all_repos = health::discover_repos(&cfg.repos, &cfg.repo_roots, &cfg.terminal.distro);
    let target = all_repos
        .iter()
        .find(|r| r.id == repo_id_or_path)
        .map(|r| r.path.clone())
        .unwrap_or(repo_id_or_path);

    if cfg!(target_os = "windows") {
        if target.starts_with('/') || target.starts_with('~') {
            std::process::Command::new("wsl.exe")
                .args([
                    "-d",
                    &cfg.terminal.distro,
                    "--",
                    "bash",
                    "-lc",
                    &format!("kiro \"{}\"", target.replace('"', "\\\"")),
                ])
                .spawn()
                .map_err(|e| format!("failed to launch kiro in WSL: {e}"))?;
        } else {
            std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", "kiro", &target])
                .spawn()
                .map_err(|e| format!("failed to launch kiro: {e}"))?;
        }
    } else {
        std::process::Command::new("kiro")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("failed to launch kiro: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn fetch_status_widget(state: State<AppState>) -> Result<Option<health::StatusWidget>, String> {
    let url = state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .status_widget_url
        .clone();
    match url {
        Some(u) if !u.trim().is_empty() => health::fetch_widget(&u).map(Some),
        _ => Ok(None),
    }
}

#[tauri::command]
fn get_repo_statuses(state: State<AppState>) -> Result<Vec<health::RepoStatus>, String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    Ok(health::inspect_repos_with_roots(
        &cfg.repos,
        &cfg.repo_roots,
        &cfg.terminal.distro,
    ))
}

#[tauri::command]
fn check_for_updates() -> Result<health::UpdateInfo, String> {
    health::check_github_release(env!("CARGO_PKG_VERSION"))
}

#[tauri::command]
fn set_workspace_mode(app: AppHandle, state: State<AppState>, mode: String) -> Result<String, String> {
    match mode.as_str() {
        "focus" => {
            for id in ["outlook", "teams", "slack", "ytmusic"] {
                if let Some(win) = app.get_webview_window(id) {
                    let _ = win.minimize();
                }
            }
            for id in ["loader", "dashboard"] {
                if let Some(win) = app.get_webview_window(id) {
                    let _ = win.unminimize();
                    let _ = win.show();
                }
            }
            if let Some(loader) = app.get_webview_window("loader") {
                let _ = loader.set_focus();
            }
            state.usage.record_focus("loader");
            Ok("focus".into())
        }
        "screenshare" => {
            for id in ["slack", "outlook", "ytmusic"] {
                if let Some(win) = app.get_webview_window(id) {
                    let _ = win.hide();
                }
            }
            Ok("screenshare".into())
        }
        "triage" => {
            for id in ["outlook", "teams", "slack", "dashboard", "loader"] {
                if let Some(win) = app.get_webview_window(id) {
                    let _ = win.unminimize();
                    let _ = win.show();
                }
            }
            Ok("triage".into())
        }
        other => Err(format!("unknown workspace mode '{other}'")),
    }
}

#[tauri::command]
fn open_url_in_browser(app: AppHandle, url: String) -> Result<(), String> {
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| format!("failed to open external browser: {e}"))
}

#[tauri::command]
fn open_url_in_shell(app: AppHandle, url: String, title: Option<String>) -> Result<(), String> {
    let t = title.unwrap_or_else(|| "Quick Web".into());
    open_url_window(&app, "quick-web", &t, &url, None)
}

#[tauri::command]
fn pty_spawn(
    app: AppHandle,
    state: State<AppState>,
    cols: u16,
    rows: u16,
) -> Result<u32, String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    state
        .pty
        .spawn(app, &cfg.terminal.command, &cfg.terminal.args, cols, rows)
}

#[tauri::command]
fn pty_write(state: State<AppState>, id: u32, data: String) -> Result<(), String> {
    state.pty.write(id, &data)
}

#[tauri::command]
fn pty_resize(state: State<AppState>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    state.pty.resize(id, cols, rows)
}

#[tauri::command]
fn pty_close(state: State<AppState>, id: u32) -> Result<(), String> {
    state.pty.close(id)
}

fn resolve_crash_token(crash: &config::CrashConfig) -> Option<String> {
    if let Some(tok) = crash.github_token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(tok.to_string());
    }
    if let Some(env_name) = crash.github_token_env.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(tok) = std::env::var(env_name) {
            if !tok.trim().is_empty() {
                return Some(tok.trim().to_string());
            }
        }
    }
    None
}

#[tauri::command]
fn get_last_crash() -> Option<String> {
    health::read_last_crash()
}

#[tauri::command]
fn clear_last_crash() {
    health::clear_last_crash_file();
}

#[tauri::command]
fn submit_crash_or_issue(
    state: State<AppState>,
    title: String,
    body: String,
    record_local: Option<bool>,
) -> Result<Option<String>, String> {
    let crash = state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .crash_reporting
        .clone();
    let clean_title = health::sanitize_crash_text(&title);
    let clean_body = health::sanitize_crash_text(&body);

    if record_local.unwrap_or(false) {
        health::write_last_crash(&format!("# {clean_title}\n\n{clean_body}"));
    }

    if let Some(token) = resolve_crash_token(&crash) {
        let url = health::submit_github_issue(&crash.github_repo, &token, &clean_title, &clean_body)?;
        health::clear_last_crash_file();
        return Ok(Some(url));
    }

    Ok(None)
}

fn install_panic_hook(crash: config::CrashConfig) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".into());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic".into()
        };

        let raw = format!(
            "Desk Loader v{} panicked at `{loc}`: {payload}",
            env!("CARGO_PKG_VERSION")
        );
        let clean = health::sanitize_crash_text(&raw);
        let body = format!(
            "### Crash Summary (Sanitized)\n- **Desk Loader:** v{}\n- **OS:** {}\n- **Detail:** `{clean}`\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        );
        health::write_last_crash(&body);

        if crash.auto_submit {
            if let Some(token) = resolve_crash_token(&crash) {
                let _ = health::submit_github_issue(
                    &crash.github_repo,
                    &token,
                    &format!("[Crash] Desk Loader v{}", env!("CARGO_PKG_VERSION")),
                    &body,
                );
            }
        }
        prev(info);
    }));
}

fn start_monitor_watcher(app: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("monitor-watcher".into())
        .spawn(move || {
            let poll_interval = Duration::from_millis(1200);
            let mut debouncer = TopologyDebouncer::new(Duration::from_millis(1500));

            loop {
                std::thread::sleep(poll_interval);

                let monitors = collect_monitors(&app);
                if monitors.is_empty() {
                    // Skip transient empty monitor lists during display driver resets.
                    continue;
                }

                let fingerprint = topology_fingerprint(&monitors);
                if debouncer.observe(fingerprint, Instant::now()).is_none() {
                    continue;
                }

                let cfg = match app.state::<AppState>().config.lock() {
                    Ok(guard) => guard.clone(),
                    Err(_) => continue,
                };
                if !cfg.auto_resnap_on_display_change {
                    continue;
                }

                let monitor_count = monitors.len();
                let app_handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    match apply_layout_with_config(&app_handle, &cfg, false) {
                        Ok(profile) => {
                            let _ = app_handle.emit(
                                "desk://layout-applied",
                                serde_json::json!({
                                    "profile": profile,
                                    "monitors": monitor_count,
                                    "reason": "display-change",
                                }),
                            );
                        }
                        Err(err) => {
                            eprintln!("desk-loader: auto-resnap failed: {err}");
                        }
                    }
                });
            }
        });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let cfg = load_config();
    install_panic_hook(cfg.crash_reporting.clone());
    let bridge_enabled = cfg.bridge.enabled;
    let bridge_port = cfg.bridge.port;
    let hotkey_cfg = cfg.hotkey.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState {
            config: Mutex::new(cfg),
            pty: PtyManager::default(),
            usage: UsageTracker::default(),
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                let state = window.state::<AppState>();
                state.usage.record_focus(window.label());
            } else if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "loader" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            if bridge_enabled {
                bridge::start_bridge(app.handle().clone(), bridge_port);
            }
            start_monitor_watcher(app.handle().clone());

            if let Some(hotkey) = hotkey_cfg.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Err(err) = app.global_shortcut().on_shortcut(hotkey, |app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if let Some(w) = app.get_webview_window("loader") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                        let _ = app.emit("desk://open-palette", ());
                    }
                }) {
                    eprintln!("desk-loader: global shortcut '{hotkey}' unavailable: {err}");
                }
            }

            let show_item = MenuItem::with_id(app, "show", "Show Loader", true, None::<&str>)?;
            let focus_item = MenuItem::with_id(app, "focus", "Focus Mode", true, None::<&str>)?;
            let share_item = MenuItem::with_id(app, "screenshare", "Screen-Share Mode", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Desk Loader", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &focus_item, &share_item, &quit_item])?;

            let _tray = TrayIconBuilder::new()
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("loader") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "focus" => {
                        let state = app.state::<AppState>();
                        let _ = set_workspace_mode(app.clone(), state, "focus".into());
                    }
                    "screenshare" => {
                        let state = app.state::<AppState>();
                        let _ = set_workspace_mode(app.clone(), state, "screenshare".into());
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            reload_config,
            get_monitors,
            preview_layout,
            apply_layout,
            launch_app,
            get_usage_summary,
            get_workspace_health,
            get_repo_statuses,
            launch_kiro_repo,
            fetch_status_widget,
            check_for_updates,
            set_workspace_mode,
            open_url_in_browser,
            open_url_in_shell,
            get_last_crash,
            clear_last_crash,
            submit_crash_or_issue,
            pty_spawn,
            pty_write,
            pty_resize,
            pty_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running desk-loader");
}
