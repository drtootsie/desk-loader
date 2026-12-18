import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';

export function isTauriRuntime() {
  return typeof window !== 'undefined' && Boolean(window.__TAURI_INTERNALS__);
}

const ptyListeners = new Map();

export async function invoke(cmd, args = {}) {
  if (isTauriRuntime()) {
    return tauriInvoke(cmd, args);
  }

  const res = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(args),
  });

  if (!res.ok) {
    const text = await res.text();
    throw new Error(text || `HTTP ${res.status}`);
  }

  const result = await res.json();

  if (cmd === 'pty_spawn' && typeof result === 'number') {
    const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${window.location.host}/ws/pty/${result}`);
    ws.onmessage = (ev) => {
      const cb = ptyListeners.get(`pty://data/${result}`);
      if (cb) cb({ payload: ev.data });
    };
    ws.onclose = () => {
      const cb = ptyListeners.get(`pty://exit/${result}`);
      if (cb) cb({ payload: 0 });
    };
  }

  return result;
}

export async function listen(event, handler) {
  if (isTauriRuntime()) {
    return tauriListen(event, handler);
  }
  ptyListeners.set(event, handler);
  return () => {
    ptyListeners.delete(event);
  };
}
