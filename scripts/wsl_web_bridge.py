#!/usr/bin/env python3
"""WSL2 Web/PWA + Edge CDP Bridge for desk-loader (zero Windows .exe)."""

from __future__ import annotations

import argparse
import asyncio
import fcntl
import json
import os
import pty
import shutil
import socket
import struct
import subprocess
import termios
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from datetime import date
from pathlib import Path
from typing import Any

from fastapi import FastAPI, WebSocket, WebSocketDisconnect
from fastapi.responses import FileResponse, JSONResponse
from fastapi.staticfiles import StaticFiles
import uvicorn

ROOT_DIR = Path(__file__).resolve().parent.parent
DIST_DIR = ROOT_DIR / "dist"
START_TIME = time.time()
CDP_URL = os.environ.get("DESK_LOADER_CDP_URL", "http://127.0.0.1:9222")

app = FastAPI(title="desk-loader WSL2 Web/CDP Bridge")
PTY_SESSIONS: dict[int, dict[str, Any]] = {}
NEXT_PTY_ID = 1


def find_config_path() -> Path | None:
    candidates = [
        ROOT_DIR / "desk-loader.toml",
        Path.home() / ".config" / "desk-loader" / "config.toml",
        ROOT_DIR / "desk-loader.example.toml",
    ]
    for path in candidates:
        if path.is_file():
            return path
    return None


def load_config() -> dict[str, Any]:
    path = find_config_path()
    if not path:
        return {"apps": [], "repos": [], "ports": [], "terminal": {"distro": "Ubuntu"}}
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    data.setdefault("apps", [])
    data.setdefault("repos", [])
    data.setdefault("repo_roots", [])
    data.setdefault("ports", [])
    data.setdefault("terminal", {"distro": os.environ.get("WSL_DISTRO_NAME", "Ubuntu")})
    return data


USAGE_STORE_PATH = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local" / "share")) / "desk-loader" / "usage.json"
USAGE_STATE: dict[str, Any] = {
    "today": date.today().isoformat(),
    "active_app": "loader",
    "started_at": time.time(),
    "switches": 0,
    "totals": {},
    "history": {},
}


def _load_usage_store() -> None:
    if not USAGE_STORE_PATH.is_file():
        return
    try:
        raw = json.loads(USAGE_STORE_PATH.read_text(encoding="utf-8"))
        if isinstance(raw, dict):
            USAGE_STATE["history"] = raw
            today = date.today().isoformat()
            USAGE_STATE["today"] = today
            if today in raw and isinstance(raw[today], dict):
                USAGE_STATE["switches"] = int(raw[today].get("switches", 0))
                USAGE_STATE["totals"] = {
                    str(k): int(v) for k, v in raw[today].get("totals", {}).items()
                }
    except Exception:
        pass


_load_usage_store()


def _compute_buckets(totals: dict[str, int]) -> tuple[int, int]:
    deep = sum(v for k, v in totals.items() if k in ("loader", "dashboard"))
    comms = sum(v for k, v in totals.items() if k in ("outlook", "teams", "slack"))
    return deep, comms


def record_usage_focus(app_id: str) -> None:
    today = date.today().isoformat()
    if USAGE_STATE["today"] != today:
        USAGE_STATE["today"] = today
        USAGE_STATE["switches"] = 0
        USAGE_STATE["totals"] = {}

    now = time.time()
    prev = USAGE_STATE.get("active_app")
    elapsed = int(now - float(USAGE_STATE.get("started_at", now)))
    if prev and elapsed >= 1:
        USAGE_STATE["totals"][prev] = int(USAGE_STATE["totals"].get(prev, 0)) + elapsed
    if prev and prev != app_id:
        USAGE_STATE["switches"] = int(USAGE_STATE["switches"]) + 1

    USAGE_STATE["active_app"] = app_id
    USAGE_STATE["started_at"] = now

    deep, comms = _compute_buckets(USAGE_STATE["totals"])
    USAGE_STATE["history"][today] = {
        "date": today,
        "switches": USAGE_STATE["switches"],
        "deep_work_sec": deep,
        "comms_sec": comms,
        "totals": dict(USAGE_STATE["totals"]),
    }
    try:
        USAGE_STORE_PATH.parent.mkdir(parents=True, exist_ok=True)
        USAGE_STORE_PATH.write_text(json.dumps(USAGE_STATE["history"], indent=2), encoding="utf-8")
    except Exception:
        pass


def get_usage_summary_payload() -> dict[str, Any]:
    totals = dict(USAGE_STATE["totals"])
    active = USAGE_STATE.get("active_app")
    if active:
        live = int(time.time() - float(USAGE_STATE.get("started_at", time.time())))
        if live > 0:
            totals[active] = int(totals.get(active, 0)) + live
    deep, comms = _compute_buckets(totals)
    history = sorted(USAGE_STATE["history"].values(), key=lambda x: x.get("date", ""), reverse=True)[:14]
    return {
        "active_app": active,
        "switches": USAGE_STATE["switches"],
        "deep_work_sec": deep,
        "comms_sec": comms,
        "totals": totals,
        "today": USAGE_STATE["today"],
        "daily_history": history,
    }


def probe_port(port: int, timeout: float = 0.25) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", int(port)), timeout=timeout):
            return True
    except OSError:
        return False


def cdp_request(path: str, method: str = "GET") -> Any:
    req = urllib.request.Request(f"{CDP_URL}{path}", method=method)
    with urllib.request.urlopen(req, timeout=1.5) as resp:
        return json.loads(resp.read().decode("utf-8"))


def open_via_edge_cdp_or_shell(url: str) -> str:
    encoded = urllib.parse.quote(url, safe=":/?&=#%+~")
    try:
        cdp_request(f"/json/new?{encoded}", method="PUT")
        return f"Opened in Edge CDP ({CDP_URL}): {url}"
    except Exception:
        pass

    if shutil.which("powershell.exe"):
        subprocess.Popen(
            ["powershell.exe", "-NoProfile", "-Command", f"Start-Process '{url}'"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        return f"Opened via Windows Edge/shell: {url}"

    if shutil.which("xdg-open"):
        subprocess.Popen(["xdg-open", url], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return f"Opened via xdg-open: {url}"

    return f"No browser launcher available for {url}"


def inspect_repos(repos: list[dict[str, Any]], repo_roots: list[str] | None = None) -> list[dict[str, Any]]:
    combined = list(repos)
    seen_paths: set[str] = set()
    for repo in repos:
        raw_path = str(repo.get("path", ""))
        if raw_path:
            try:
                seen_paths.add(str(Path(os.path.expanduser(raw_path)).resolve()).lower())
            except Exception:
                seen_paths.add(raw_path.lower())

    for root_raw in repo_roots or []:
        root_dir = Path(os.path.expanduser(str(root_raw)))
        if not root_dir.is_dir():
            continue
        for child in sorted(root_dir.iterdir()):
            if not child.is_dir():
                continue
            if not ((child / ".git").exists() or (child / ".kiro").is_dir() or (child / ".aidlc").is_dir()):
                continue
            norm = str(child.resolve()).lower()
            if norm in seen_paths:
                continue
            seen_paths.add(norm)
            combined.append(
                {
                    "id": f"auto-{child.name}",
                    "name": child.name,
                    "path": f"{root_raw.rstrip('/')}/{child.name}" if root_raw.startswith(("~", "/")) else str(child),
                    "group": "Discovered",
                }
            )

    results = []
    for repo in combined:
        raw_path = str(repo.get("path", ""))
        expanded = Path(os.path.expanduser(raw_path))
        branch = None
        has_aidlc = False
        if expanded.is_dir():
            has_aidlc = (expanded / ".aidlc").is_dir()
            try:
                out = subprocess.check_output(
                    ["git", "-C", str(expanded), "rev-parse", "--abbrev-ref", "HEAD"],
                    stderr=subprocess.DEVNULL,
                    timeout=1.5,
                )
                branch = out.decode("utf-8").strip()
            except Exception:
                branch = None
        results.append(
            {
                "id": repo.get("id") or repo.get("name") or raw_path,
                "name": repo.get("name") or expanded.name,
                "path": raw_path,
                "group": repo.get("group"),
                "exists": expanded.is_dir(),
                "branch": branch,
                "spec_count": 0,
                "tasks_total": 0,
                "tasks_done": 0,
                "has_aidlc": has_aidlc,
            }
        )
    return results


@app.post("/api/invoke/{cmd}")
async def invoke_command(cmd: str, payload: dict[str, Any] | None = None) -> JSONResponse:
    args = payload or {}
    cfg = load_config()

    if cmd in ("get_config", "reload_config"):
        return JSONResponse(cfg)

    if cmd == "get_monitors":
        return JSONResponse(
            [
                {
                    "index": 0,
                    "name": "WSL2 Web / Edge PWA",
                    "x": 0,
                    "y": 0,
                    "width": 1920,
                    "height": 1080,
                    "scale_factor": 1.0,
                    "is_portrait": False,
                }
            ]
        )

    if cmd == "preview_layout":
        return JSONResponse(["web-cdp", []])

    if cmd == "get_usage_summary":
        return JSONResponse(get_usage_summary_payload())

    if cmd == "record_focus":
        if args.get("appId"):
            record_usage_focus(str(args["appId"]))
        return JSONResponse(get_usage_summary_payload())

    if cmd == "get_workspace_health":
        ports = []
        for entry in cfg.get("ports", []):
            if isinstance(entry, dict):
                port_num = int(entry["port"])
                label = entry.get("label")
            else:
                port_num = int(entry)
                label = None
            ports.append({"port": port_num, "label": label, "open": probe_port(port_num)})
        uptime_secs = int(time.time() - START_TIME)
        return JSONResponse(
            {
                "wsl_distro": os.environ.get("WSL_DISTRO_NAME", cfg.get("terminal", {}).get("distro", "Ubuntu")),
                "wsl_running": True,
                "wsl_uptime": f"{uptime_secs // 60}m {uptime_secs % 60}s",
                "version": "0.1.0-wsl2-web",
                "ports": ports,
            }
        )

    if cmd == "get_repo_statuses":
        return JSONResponse(inspect_repos(cfg.get("repos", []), cfg.get("repo_roots", [])))

    if cmd == "fetch_status_widget":
        widget_url = cfg.get("status_widget_url")
        if not widget_url:
            return JSONResponse(None)
        try:
            with urllib.request.urlopen(widget_url, timeout=1.5) as resp:
                return JSONResponse(json.loads(resp.read().decode("utf-8")))
        except Exception:
            return JSONResponse(None)

    if cmd == "get_cdp_targets":
        try:
            targets = cdp_request("/json/list")
            return JSONResponse(targets)
        except Exception as exc:
            return JSONResponse({"error": str(exc), "targets": []}, status_code=200)

    if cmd in ("launch_app", "open_url_in_browser", "open_url_in_shell"):
        url = args.get("url")
        if args.get("appId"):
            record_usage_focus(str(args["appId"]))
        if not url and args.get("appId"):
            match = next((a for a in cfg.get("apps", []) if a.get("id") == args["appId"]), None)
            url = match.get("url") if match else None
        if not url:
            return JSONResponse({"error": "missing url or appId"}, status_code=400)
        return JSONResponse(open_via_edge_cdp_or_shell(url))

    if cmd == "pty_spawn":
        global NEXT_PTY_ID
        cols = int(args.get("cols", 80))
        rows = int(args.get("rows", 24))
        master_fd, slave_fd = pty.openpty()
        fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        shell = os.environ.get("SHELL", "/bin/bash")
        proc = subprocess.Popen(
            [shell, "-l"],
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            close_fds=True,
            start_new_session=True,
            cwd=str(Path.home()),
        )
        os.close(slave_fd)
        pty_id = NEXT_PTY_ID
        NEXT_PTY_ID += 1
        PTY_SESSIONS[pty_id] = {"fd": master_fd, "proc": proc}
        return JSONResponse(pty_id)

    if cmd == "pty_write":
        pty_id = int(args["id"])
        data = str(args.get("data", ""))
        sess = PTY_SESSIONS.get(pty_id)
        if sess:
            os.write(sess["fd"], data.encode("utf-8"))
        return JSONResponse(None)

    if cmd == "pty_resize":
        pty_id = int(args["id"])
        cols = int(args.get("cols", 80))
        rows = int(args.get("rows", 24))
        sess = PTY_SESSIONS.get(pty_id)
        if sess:
            fcntl.ioctl(sess["fd"], termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        return JSONResponse(None)

    if cmd == "pty_close":
        pty_id = int(args["id"])
        sess = PTY_SESSIONS.pop(pty_id, None)
        if sess:
            try:
                os.close(sess["fd"])
            except OSError:
                pass
            sess["proc"].terminate()
        return JSONResponse(None)

    return JSONResponse(None)


@app.websocket("/ws/pty/{pty_id}")
async def pty_websocket(websocket: WebSocket, pty_id: int) -> None:
    await websocket.accept()
    sess = PTY_SESSIONS.get(pty_id)
    if not sess:
        await websocket.close()
        return
    fd = sess["fd"]
    loop = asyncio.get_running_loop()

    def on_read() -> None:
        try:
            chunk = os.read(fd, 4096).decode("utf-8", errors="replace")
            if chunk:
                asyncio.create_task(websocket.send_text(chunk))
        except OSError:
            pass

    loop.add_reader(fd, on_read)
    try:
        while True:
            msg = await websocket.receive_text()
            os.write(fd, msg.encode("utf-8"))
    except WebSocketDisconnect:
        pass
    finally:
        loop.remove_reader(fd)


if DIST_DIR.is_dir():
    app.mount("/", StaticFiles(directory=str(DIST_DIR), html=True), name="static")


def main() -> None:
    parser = argparse.ArgumentParser(description="desk-loader WSL2 Web/PWA + Edge CDP Bridge")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=4175)
    parser.add_argument("--launch-edge", action="store_true", help="Open Edge PWA with CDP on 9222")
    args = parser.parse_args()

    if args.launch_edge and shutil.which("powershell.exe"):
        edge_cmd = (
            "$cdpProfile = Join-Path $env:LOCALAPPDATA 'desk-loader-edge'; "
            f"Start-Process msedge.exe -ArgumentList "
            f"'--remote-debugging-port=9222',\"--user-data-dir=$cdpProfile\",'--app=http://{args.host}:{args.port}'"
        )
        subprocess.Popen(["powershell.exe", "-NoProfile", "-Command", edge_cmd])

    uvicorn.run(app, host=args.host, port=args.port, log_level="info")


if __name__ == "__main__":
    main()
