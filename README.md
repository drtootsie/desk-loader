# Desk Loader

An open-source, adaptive multi-monitor **Tauri v2 (Rust + WebView2)** workspace shell for Windows + WSL2.

📖 **[Read the Visual Guide & Quickstart (GitHub Pages)](https://www.pepperpancoast.com/desk-loader/)** · 📦 **[Download Latest Windows Release](https://github.com/drtootsie/desk-loader/releases/latest)**

![Desk Loader Workspace](docs/assets/main-workspace.png)

Consolidates your **Ubuntu WSL2 terminal**, **Outlook**, **Teams**, **Slack**, **YouTube Music**, **local dashboards**, **Kiro/AI-DLC repos (`Ctrl+K`)**, and **browser launching** into one lightweight, config-driven launcher—with **zero Graph API dependencies** and persistent corporate SSO.

## Features

- **Adaptive Monitor Profiles (`single`, `dual`, `triple`):** Automatically detects connected displays (`available_monitors()`), adapts `left`/`right` splits into `top`/`bottom` stacks on **portrait/vertical** monitors, and snaps every app to its zone (`Ctrl+Shift+L`).
- **Embedded Ubuntu WSL2 Terminal:** Real PTY (`portable-pty` + `xterm.js`) running `wsl.exe -d Ubuntu` with multi-tab support (`Ctrl+Shift+T`).
- **Shared SSO WebView2 Apps:** Hosts Outlook, Teams, Slack, YouTube Music, and your `localhost` dashboard in persistent WebView2 windows (`Ctrl+1..5`).
- **Quick URL & WSL2 Browser Bridge (`Ctrl+K` + `:47890`):** Launch any URL into your default host browser or a Desk Loader WebView window, including from inside Ubuntu WSL2 via `scripts/desk-loader-open` (`export BROWSER=desk-loader-open`).

## Quick Start

```bash
npm install
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri dev
```

Copy `desk-loader.example.toml` to `desk-loader.toml` (or `~/.config/desk-loader/config.toml`) to customize apps, URLs, and monitor profiles.

## License

MIT
