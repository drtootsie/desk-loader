import React, { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';

function normalizeUrl(raw) {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  if (/^localhost(:\d+)?(\/.*)?$/i.test(trimmed)) return `http://${trimmed}`;
  if (trimmed.includes('.') && !trimmed.includes(' ')) return `https://${trimmed}`;
  return `https://www.google.com/search?q=${encodeURIComponent(trimmed)}`;
}

function formatDuration(secs = 0) {
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m`;
  const hrs = Math.floor(mins / 60);
  return `${hrs}h ${mins % 60}m`;
}

function TerminalPane({ tabId, active, onExit }) {
  const hostRef = useRef(null);
  const ptyIdRef = useRef(null);
  const fitRef = useRef(null);
  const termRef = useRef(null);

  useEffect(() => {
    const term = new Terminal({
      cursorBlink: true,
      fontFamily: '"JetBrainsMono Nerd Font", "Cascadia Code", monospace',
      fontSize: 13,
      theme: {
        background: '#0d1117',
        foreground: '#e6edf3',
        cursor: '#58a6ff',
      },
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(hostRef.current);
    fitAddon.fit();

    termRef.current = term;
    fitRef.current = fitAddon;

    let unlistenOut = () => {};
    let unlistenExit = () => {};
    let disposed = false;

    (async () => {
      try {
        unlistenOut = await listen('pty-output', (ev) => {
          if (ev.payload.id === ptyIdRef.current) {
            term.write(ev.payload.data);
          }
        });
        unlistenExit = await listen('pty-exit', (ev) => {
          if (ev.payload.id === ptyIdRef.current) {
            term.writeln('\r\n[session exited]');
            onExit?.(tabId);
          }
        });

        const id = await invoke('pty_spawn', { cols: term.cols, rows: term.rows });
        if (disposed) {
          await invoke('pty_close', { id });
          return;
        }
        ptyIdRef.current = id;

        term.onData((data) => {
          if (ptyIdRef.current != null) {
            invoke('pty_write', { id: ptyIdRef.current, data });
          }
        });
      } catch (err) {
        term.writeln(`\r\n[PTY unavailable in preview mode: ${err}]`);
      }
    })();

    const onResize = () => {
      fitAddon.fit();
      if (ptyIdRef.current != null) {
        invoke('pty_resize', { id: ptyIdRef.current, cols: term.cols, rows: term.rows });
      }
    };
    window.addEventListener('resize', onResize);

    return () => {
      disposed = true;
      window.removeEventListener('resize', onResize);
      unlistenOut();
      unlistenExit();
      if (ptyIdRef.current != null) {
        invoke('pty_close', { id: ptyIdRef.current }).catch(() => {});
      }
      term.dispose();
    };
  }, [tabId, onExit]);

  useEffect(() => {
    if (active && fitRef.current) {
      fitRef.current.fit();
      termRef.current?.focus();
    }
  }, [active]);

  return (
    <div
      ref={hostRef}
      className="terminal-host"
      style={{ display: active ? 'block' : 'none' }}
    />
  );
}

export default function App() {
  const [config, setConfig] = useState(null);
  const [monitors, setMonitors] = useState([]);
  const [activeProfile, setActiveProfile] = useState('single');
  const [tabs, setTabs] = useState([{ id: 1, title: 'Ubuntu 1' }]);
  const [activeTab, setActiveTab] = useState(1);
  const [urlInput, setUrlInput] = useState('');
  const [statusMsg, setStatusMsg] = useState('');
  const [usage, setUsage] = useState(null);
  const urlInputRef = useRef(null);
  const nextTabId = useRef(2);

  useEffect(() => {
    const refreshUsage = () => {
      invoke('get_usage_summary')
        .then(setUsage)
        .catch(() => {});
    };

    (async () => {
      try {
        const [cfg, mons, preview] = await Promise.all([
          invoke('get_config'),
          invoke('get_monitors'),
          invoke('preview_layout'),
        ]);
        setConfig(cfg);
        setMonitors(mons);
        setActiveProfile(preview[0]);
        refreshUsage();
      } catch (err) {
        setStatusMsg(`Preview mode (${err})`);
      }
    })();

    const timer = setInterval(refreshUsage, 15000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKeyDown = (e) => {
      if (e.ctrlKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        urlInputRef.current?.focus();
        urlInputRef.current?.select();
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'l') {
        e.preventDefault();
        handleApplyLayout(true);
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'm') {
        e.preventDefault();
        handleWorkspaceMode('screenshare');
      } else if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 't') {
        e.preventDefault();
        addTab();
      } else if (e.ctrlKey && /^[1-9]$/.test(e.key) && config?.apps) {
        const idx = Number(e.key) - 1;
        if (config.apps[idx]) {
          e.preventDefault();
          handleLaunchApp(config.apps[idx].id);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [config]);

  const addTab = () => {
    const id = nextTabId.current++;
    setTabs((prev) => [...prev, { id, title: `Ubuntu ${id}` }]);
    setActiveTab(id);
  };

  const handleLaunchApp = async (appId) => {
    try {
      await invoke('launch_app', { appId });
      setStatusMsg(`Focused ${appId}`);
    } catch (err) {
      setStatusMsg(`Failed to launch ${appId}: ${err}`);
    }
  };

  const handleApplyLayout = async (launchMissing = true) => {
    try {
      const profile = await invoke('apply_layout', { launchMissing });
      setActiveProfile(profile);
      setStatusMsg(`Applied '${profile}' layout across ${monitors.length} display(s)`);
    } catch (err) {
      setStatusMsg(`Layout error: ${err}`);
    }
  };

  const handleWorkspaceMode = async (mode) => {
    try {
      await invoke('set_workspace_mode', { mode });
      setStatusMsg(`Mode: ${mode}`);
    } catch (err) {
      setStatusMsg(`Mode error: ${err}`);
    }
  };

  const handleOpenUrl = async (target) => {
    const url = normalizeUrl(urlInput);
    if (!url) return;
    try {
      if (target === 'browser') {
        await invoke('open_url_in_browser', { url });
        setStatusMsg(`Opened in host browser: ${url}`);
      } else {
        await invoke('open_url_in_shell', { url, title: url });
        setStatusMsg(`Opened in shell window: ${url}`);
      }
      setUrlInput('');
    } catch (err) {
      setStatusMsg(`Open failed: ${err}`);
    }
  };

  return (
    <div className="shell-root">
      <header className="top-bar">
        <div className="brand">
          <span className="dot" />
          <strong>Desk Loader</strong>
          <span className="pill">{activeProfile} ({monitors.length || 1} disp)</span>
        </div>

        <nav className="app-bar" aria-label="Workspace Apps">
          {(config?.apps ?? []).map((app) => (
            <button
              key={app.id}
              type="button"
              className="app-btn"
              onClick={() => handleLaunchApp(app.id)}
              title={`${app.name} (${app.hotkey || ''})`}
            >
              <span>{app.name}</span>
              {app.hotkey && <kbd>{app.hotkey.replace('Ctrl+', '^')}</kbd>}
            </button>
          ))}
        </nav>

        <div className="actions">
          <button
            type="button"
            className="app-btn"
            onClick={() => handleWorkspaceMode('focus')}
            title="Minimize comms & focus Ubuntu + Dashboard"
          >
            Focus
          </button>
          <button
            type="button"
            className="app-btn"
            onClick={() => handleWorkspaceMode('screenshare')}
            title="Hide Slack/Outlook/Music before sharing screen (Ctrl+Shift+M)"
          >
            Share-Safe
          </button>
          <button
            type="button"
            className="primary-btn"
            onClick={() => handleApplyLayout(true)}
            title="Snap all apps to detected monitors (Ctrl+Shift+L)"
          >
            Tile All
          </button>
        </div>
      </header>

      <div className="url-bar">
        <input
          ref={urlInputRef}
          type="text"
          value={urlInput}
          onChange={(e) => setUrlInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') handleOpenUrl(e.shiftKey ? 'shell' : 'browser');
          }}
          placeholder="Ctrl+K — Jump to URL, localhost port, or web search (Enter = Host Browser, Shift+Enter = Shell)"
          aria-label="Quick URL or web search"
        />
        <button type="button" onClick={() => handleOpenUrl('browser')}>
          Browser
        </button>
        <button type="button" onClick={() => handleOpenUrl('shell')}>
          Shell Win
        </button>
      </div>

      <div className="tab-strip">
        {tabs.map((t) => (
          <button
            key={t.id}
            type="button"
            className={`tab-btn ${t.id === activeTab ? 'active' : ''}`}
            onClick={() => setActiveTab(t.id)}
          >
            {t.title}
          </button>
        ))}
        <button type="button" className="tab-add" onClick={addTab} title="New Ubuntu tab (Ctrl+Shift+T)">
          + Ubuntu
        </button>
      </div>

      <main className="terminal-stage">
        {tabs.map((t) => (
          <TerminalPane key={t.id} tabId={t.id} active={t.id === activeTab} />
        ))}
      </main>

      <footer className="status-bar">
        <span>
          {monitors.length
            ? monitors
                .map((m) => `M${m.index + 1}: ${m.width}x${m.height}${m.is_portrait ? ' (Portrait)' : ''}`)
                .join('  |  ')
            : 'Single-monitor fallback'}
        </span>
        <span>
          {usage
            ? `Focus: ${formatDuration(usage.deep_work_sec)} | Comms: ${formatDuration(usage.comms_sec)} | ${usage.switches} switches`
            : statusMsg || 'WSL bridge :47890 ready'}
        </span>
      </footer>
    </div>
  );
}
