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
    data.setdefault("ports", [])
    data.setdefault("terminal", {"distro": os.environ.get("WSL_DISTRO_NAME", "Ubuntu")})
    return data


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


def inspect_repos(repos: list[dict[str, Any]]) -> list[dict[str, Any]]:
    results = []
    for repo in repos:
        raw_path = str(repo.get("path", ""))
        expanded = Path(os.path.expanduser(raw_path))
        branch = None
        if expanded.is_dir():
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
                "branch": branch,
                "tasks_total": 0,
                "tasks_done": 0,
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
        return JSONResponse({"session_seconds": int(time.time() - START_TIME), "by_app": {}})

    if cmd == "get_workspace_health":
        ports = [{"port": int(p), "open": probe_port(int(p))} for p in cfg.get("ports", [])]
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
        return JSONResponse(inspect_repos(cfg.get("repos", [])))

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
