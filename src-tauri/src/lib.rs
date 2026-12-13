pub mod bridge;
pub mod config;
pub mod layout;
pub mod pty;

use config::{load_config, DeskConfig};
use layout::{resolve_layout, MonitorRect, WindowBounds};
use pty::PtyManager;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Position, Size, State, WebviewUrl,
    WebviewWindowBuilder,
};
use tauri_plugin_opener::OpenerExt;
use url::Url;

pub struct AppState {
    pub config: Mutex<DeskConfig>,
    pub pty: PtyManager,
}

fn sso_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("desk-loader").join("webview-sso"))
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

    if let Some(dir) = sso_data_dir() {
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
fn get_monitors(app: AppHandle) -> Vec<MonitorRect> {
    collect_monitors(&app)
}

#[tauri::command]
fn preview_layout(app: AppHandle, state: State<AppState>) -> Result<(String, Vec<WindowBounds>), String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?;
    let monitors = collect_monitors(&app);
    Ok(resolve_layout(&monitors, &cfg))
}

#[tauri::command]
fn apply_layout(app: AppHandle, state: State<AppState>, launch_missing: bool) -> Result<String, String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let monitors = collect_monitors(&app);
    let (profile_name, placements) = resolve_layout(&monitors, &cfg);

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
                open_url_window(&app, &app_cfg.id, &app_cfg.name, &app_cfg.url, Some(b))?;
            }
        }
    }

    Ok(profile_name)
}

#[tauri::command]
fn launch_app(app: AppHandle, state: State<AppState>, app_id: String) -> Result<(), String> {
    let cfg = state.config.lock().map_err(|e| e.to_string())?.clone();
    let app_cfg = cfg
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| format!("unknown app '{app_id}'"))?;
    let monitors = collect_monitors(&app);
    let (_, placements) = resolve_layout(&monitors, &cfg);
    let bounds = placements.into_iter().find(|b| b.app == app_id);
    open_url_window(&app, &app_cfg.id, &app_cfg.name, &app_cfg.url, bounds.as_ref())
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let cfg = load_config();
    let bridge_enabled = cfg.bridge.enabled;
    let bridge_port = cfg.bridge.port;

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            config: Mutex::new(cfg),
            pty: PtyManager::default(),
        })
        .setup(move |app| {
            if bridge_enabled {
                bridge::start_bridge(app.handle().clone(), bridge_port);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            get_monitors,
            preview_layout,
            apply_layout,
            launch_app,
            open_url_in_browser,
            open_url_in_shell,
            pty_spawn,
            pty_write,
            pty_resize,
            pty_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running desk-loader");
}
