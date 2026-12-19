import React, { useEffect, useRef, useState } from 'react';
import { invoke, listen } from './runtimeBridge';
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
  const [healthView, setHealthView] = useState(false);
  const [workspaceHealth, setWorkspaceHealth] = useState(null);
  const [repoStatuses, setRepoStatuses] = useState([]);
  const [statusWidget, setStatusWidget] = useState(null);
  const [updateInfo, setUpdateInfo] = useState(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [paletteQuery, setPaletteQuery] = useState('');
  const [paletteIndex, setPaletteIndex] = useState(0);
  const [lastCrash, setLastCrash] = useState(null);
  const urlInputRef = useRef(null);
  const paletteInputRef = useRef(null);
  const nextTabId = useRef(2);

  const refreshHealth = async () => {
    try {
      const [u, wh, sw, rs] = await Promise.all([
        invoke('get_usage_summary').catch(() => null),
        invoke('get_workspace_health').catch(() => null),
        invoke('fetch_status_widget').catch(() => null),
        invoke('get_repo_statuses').catch(() => []),
      ]);
      if (u) setUsage(u);
      if (wh) setWorkspaceHealth(wh);
      setStatusWidget(sw);
      if (Array.isArray(rs)) setRepoStatuses(rs);
    } catch {
      // ignore in browser preview mode
    }
  };

  useEffect(() => {
    (async () => {
      try {
        const [cfg, mons, preview, crash] = await Promise.all([
          invoke('get_config'),
          invoke('get_monitors'),
          invoke('preview_layout'),
          invoke('get_last_crash').catch(() => null),
        ]);
        setConfig(cfg);
        setMonitors(mons);
        setActiveProfile(preview[0]);
        if (crash) setLastCrash(crash);
        refreshHealth();
      } catch (err) {
        setStatusMsg(`Preview mode (${err})`);
      }
    })();

    let timer = setInterval(refreshHealth, 15000);
    let unlistenPalette = () => {};
    listen('desk://open-palette', () => {
      setPaletteQuery('');
      setPaletteIndex(0);
      setPaletteOpen(true);
      setTimeout(() => paletteInputRef.current?.focus(), 0);
    })
      .then((fn) => {
        unlistenPalette = fn;
      })
      .catch(() => {});

    let unlistenLayout = () => {};
    listen('desk://layout-applied', async (event) => {
      try {
        const [mons, preview] = await Promise.all([
          invoke('get_monitors'),
          invoke('preview_layout'),
        ]);
        setMonitors(mons);
        const profile = event?.payload?.profile ?? preview[0];
        setActiveProfile(profile);
        setStatusMsg(`Auto-snapped '${profile}' layout (${mons.length} display(s))`);
      } catch {
        // ignore in browser preview mode
      }
    })
      .then((fn) => {
        unlistenLayout = fn;
      })
      .catch(() => {});

    const onUnhandledError = (ev) => {
      const msg = ev?.message || ev?.reason?.message || String(ev?.reason || 'Unknown UI error');
      const body = `${buildSanitizedIssueBody()}\n\n### Runtime Error\n\`\`\`\n${msg}\n\`\`\``;
      invoke('submit_crash_or_issue', {
        title: `[Crash] UI Error (${updateInfo?.current_version ?? '0.1.0'})`,
        body,
        recordLocal: true,
      })
        .then((issueUrl) => {
          if (issueUrl) {
            setStatusMsg(`Auto-submitted crash issue: ${issueUrl}`);
          } else {
            setLastCrash(body);
          }
        })
        .catch(() => {});
    };

    window.addEventListener('error', onUnhandledError);
    window.addEventListener('unhandledrejection', onUnhandledError);

    return () => {
      clearInterval(timer);
      unlistenPalette();
      unlistenLayout();
      window.removeEventListener('error', onUnhandledError);
      window.removeEventListener('unhandledrejection', onUnhandledError);
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (e) => {
      if (e.key === 'Escape' && paletteOpen) {
        e.preventDefault();
        setPaletteOpen(false);
      } else if (e.ctrlKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteQuery('');
        setPaletteIndex(0);
        setPaletteOpen((prev) => !prev);
        setTimeout(() => paletteInputRef.current?.focus(), 0);
      } else if (e.ctrlKey && e.key.toLowerCase() === 'l' && !e.shiftKey) {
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
  }, [config, paletteOpen]);

  const handleLaunchKiro = async (repoIdOrPath, label) => {
    try {
      await invoke('launch_kiro_repo', { repoIdOrPath });
      setStatusMsg(`Launched Kiro: ${label || repoIdOrPath}`);
      setPaletteOpen(false);
    } catch (err) {
      setStatusMsg(`Kiro launch failed: ${err}`);
    }
  };

  const addTab = () => {
    const id = nextTabId.current++;
    setTabs((prev) => [...prev, { id, title: `Ubuntu ${id}` }]);
    setActiveTab(id);
    setHealthView(false);
  };

  const buildSanitizedIssueBody = () => {
    const version = updateInfo?.current_version ?? workspaceHealth?.version ?? '0.1.0';
    const displayLines = monitors.length
      ? monitors.map((m) => `M${m.index + 1}: ${m.width}x${m.height}${m.is_portrait ? ' (Portrait)' : ''}`).join(', ')
      : 'Single-monitor fallback';
    const wslLine = workspaceHealth
      ? `${workspaceHealth.wsl_distro} (${workspaceHealth.wsl_running ? 'Online' : 'Offline'})`
      : 'Unknown';

    return [
      '### Environment (Sanitized — zero URLs, repo paths, or PII)',
      `- **Desk Loader:** v${version}`,
      `- **Monitors (${monitors.length || 1}):** ${displayLines}`,
      `- **Active Profile:** ${activeProfile}`,
      `- **WSL:** ${wslLine}`,
      `- **Configured Counts:** ${config?.apps?.length ?? 0} apps, ${config?.repos?.length ?? 0} repos`,
      '',
      '### What Happened / Feedback',
      '- ',
    ].join('\n');
  };

  const handleReportIssue = async (openBrowser = false) => {
    const body = buildSanitizedIssueBody();
    try {
      await navigator.clipboard?.writeText(body);
      setStatusMsg('Copied sanitized diagnostics to clipboard');
    } catch {
      // clipboard may be restricted in preview
    }
    if (openBrowser) {
      try {
        const issueUrl = await invoke('submit_crash_or_issue', {
          title: '[Feedback] Desk Loader Issue',
          body,
          recordLocal: false,
        });
        if (issueUrl) {
          setStatusMsg(`Published GitHub Issue: ${issueUrl}`);
          await invoke('open_url_in_browser', { url: issueUrl });
          return;
        }
      } catch (err) {
        setStatusMsg(`PAT submit failed (${err}); opening browser draft...`);
      }

      const repo = config?.crash_reporting?.github_repo || 'drtootsie/desk-loader';
      const url = `https://github.com/${repo}/issues/new?title=${encodeURIComponent(
        '[Feedback] '
      )}&body=${encodeURIComponent(body)}`;
      await invoke('open_url_in_browser', { url }).catch((err) =>
        setStatusMsg(`Failed to open GitHub Issues: ${err}`)
      );
    }
  };

  const handleCheckUpdates = async () => {
    setCheckingUpdate(true);
    try {
      const info = await invoke('check_for_updates');
      setUpdateInfo(info);
      setStatusMsg(
        info.update_available
          ? `Update available: v${info.latest_version}`
          : `Up to date (v${info.current_version})`
      );
    } catch (err) {
      setStatusMsg(`Update check failed: ${err}`);
    } finally {
      setCheckingUpdate(false);
    }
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

  const handleReloadConfig = async () => {
    try {
      const [cfg, mons, preview] = await Promise.all([
        invoke('reload_config'),
        invoke('get_monitors'),
        invoke('preview_layout'),
      ]);
      setConfig(cfg);
      setMonitors(mons);
      setActiveProfile(preview[0]);
      await refreshHealth();
      setStatusMsg(
        `Reloaded desk-loader.toml (${cfg?.apps?.length ?? 0} apps, ${cfg?.repos?.length ?? 0} repos)`
      );
    } catch (err) {
      setStatusMsg(`Config reload failed: ${err}`);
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
            onClick={() => {
              setPaletteQuery('');
              setPaletteOpen(true);
              setTimeout(() => paletteInputRef.current?.focus(), 0);
            }}
            title="Command Palette & Kiro Repo Launcher (Ctrl+K)"
          >
            Palette <kbd>^K</kbd>
          </button>
          <button
            type="button"
            className="app-btn"
            onClick={() => handleApplyLayout(false)}
            title="Re-detect monitors and re-snap open windows after dock/undock"
          >
            Re-Snap
          </button>
          <button
            type="button"
            className="app-btn"
            onClick={handleReloadConfig}
            title="Hot-reload desk-loader.toml (apps, repos, ports, and layout profiles)"
          >
            Reload Config
          </button>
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
          placeholder="Ctrl+L — Jump to URL, localhost port, or web search (Enter = Host Browser, Shift+Enter = Shell)"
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
            className={`tab-btn ${!healthView && t.id === activeTab ? 'active' : ''}`}
            onClick={() => {
              setActiveTab(t.id);
              setHealthView(false);
            }}
          >
            {t.title}
          </button>
        ))}
        <button type="button" className="tab-add" onClick={addTab} title="New Ubuntu tab (Ctrl+Shift+T)">
          + Ubuntu
        </button>
        <button
          type="button"
          className={`tab-btn tab-health ${healthView ? 'active' : ''}`}
          onClick={() => {
            setHealthView(true);
            refreshHealth();
          }}
          title="Workspace Health, Readiness Pill & Updates"
        >
          Health & Updates
        </button>
      </div>

      {lastCrash && (
        <div className="url-bar" style={{ background: '#3a1d24', borderBottomColor: '#f85149' }}>
          <span style={{ flex: 1, fontSize: 12 }}>
            Previous crash report captured (sanitized). Submit to GitHub Issues?
          </span>
          <button
            type="button"
            className="primary-btn"
            onClick={async () => {
              const repo = config?.crash_reporting?.github_repo || 'drtootsie/desk-loader';
              try {
                const issueUrl = await invoke('submit_crash_or_issue', {
                  title: '[Crash] Desk Loader Crash Report',
                  body: lastCrash,
                  recordLocal: false,
                });
                if (issueUrl) {
                  setStatusMsg(`Published crash issue: ${issueUrl}`);
                  setLastCrash(null);
                  return;
                }
              } catch {
                // fall back to browser
              }
              await invoke('open_url_in_browser', {
                url: `https://github.com/${repo}/issues/new?title=${encodeURIComponent(
                  '[Crash] Desk Loader Crash Report'
                )}&body=${encodeURIComponent(lastCrash)}`,
              });
              await invoke('clear_last_crash').catch(() => {});
              setLastCrash(null);
            }}
          >
            Submit Crash Issue
          </button>
          <button
            type="button"
            className="app-btn"
            onClick={async () => {
              await invoke('clear_last_crash').catch(() => {});
              setLastCrash(null);
            }}
          >
            Dismiss
          </button>
        </div>
      )}

      <main className="terminal-stage">
        {tabs.map((t) => (
          <TerminalPane key={t.id} tabId={t.id} active={!healthView && t.id === activeTab} />
        ))}
        {healthView && (
          <section className="health-panel" aria-label="Workspace Health and Updates">
            <div className="health-grid">
              <div className="health-card">
                <h3>Focus & Comms Telemetry</h3>
                <p className="health-metric">
                  {usage
                    ? `${Math.round(
                        (usage.deep_work_sec /
                          Math.max(1, usage.deep_work_sec + usage.comms_sec)) *
                          100
                      )}% Focus`
                    : 'No usage yet'}
                </p>
                <p className="health-sub">
                  Focus: {formatDuration(usage?.deep_work_sec)} • Comms: {formatDuration(usage?.comms_sec)} •{' '}
                  {usage?.switches ?? 0} switches
                </p>
                {usage?.totals && Object.keys(usage.totals).length > 0 && (
                  <ul className="health-list">
                    {Object.entries(usage.totals)
                      .sort((a, b) => b[1] - a[1])
                      .map(([win, secs]) => (
                        <li key={win}>
                          <span>{win}</span>
                          <strong>{formatDuration(secs)}</strong>
                        </li>
                      ))}
                  </ul>
                )}
                {usage?.daily_history?.length > 1 && (
                  <ul className="health-list" aria-label="Recent Daily Usage">
                    {usage.daily_history.slice(0, 7).map((day) => (
                      <li key={day.date}>
                        <span>{day.date === usage.today ? `${day.date} (today)` : day.date}</span>
                        <strong>
                          F {formatDuration(day.deep_work_sec)} • C {formatDuration(day.comms_sec)} • {day.switches} sw
                        </strong>
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              <div className="health-card">
                <h3>WSL2 & System Health</h3>
                <p className="health-metric">
                  {workspaceHealth?.wsl_distro ?? config?.terminal?.distro ?? 'Ubuntu'}
                </p>
                <p className="health-sub">
                  Status: {workspaceHealth?.wsl_running ? 'Online' : 'Offline'} • Uptime:{' '}
                  {workspaceHealth?.wsl_uptime ?? '—'}
                </p>
                <p className="health-sub">
                  Desk Loader v{workspaceHealth?.version ?? '0.1.0'} • Profile: {activeProfile}
                </p>
                {workspaceHealth?.ports?.length > 0 && (
                  <div className="port-pills">
                    {workspaceHealth.ports.map((p) => (
                      <span
                        key={`${p.port}-${p.label || ''}`}
                        className={`widget-pill ${p.open ? 'tone-good' : 'tone-bad'}`}
                      >
                        {p.label ? `${p.label} (:${p.port})` : `:${p.port}`} {p.open ? 'UP' : 'DOWN'}
                      </span>
                    ))}
                  </div>
                )}
                <div className="health-actions">
                  <button type="button" className="app-btn" onClick={refreshHealth}>
                    Refresh
                  </button>
                  <button type="button" className="app-btn" onClick={() => handleLaunchApp('dashboard')}>
                    Open Full Health Dashboard
                  </button>
                </div>
              </div>

              <div className="health-card">
                <h3>External Status Widget</h3>
                {statusWidget ? (
                  <>
                    <p className={`health-metric tone-${statusWidget.tone || 'neutral'}`}>
                      {statusWidget.label}: {statusWidget.value}
                    </p>
                    {statusWidget.detail && <p className="health-sub">{statusWidget.detail}</p>}
                  </>
                ) : (
                  <p className="health-sub">
                    Set <code>status_widget_url</code> in <code>desk-loader.toml</code> (for example{' '}
                    <code>http://localhost:8000/api/status-widget</code>) to display RingConn/Garmin readiness here
                    and in the status bar.
                  </p>
                )}
              </div>

              <div className="health-card">
                <h3>Kiro &amp; AI-DLC Repos</h3>
                {repoStatuses.length > 0 ? (
                  <ul className="health-list">
                    {repoStatuses.map((r) => (
                      <li key={r.id}>
                        <span>
                          <strong>{r.name}</strong>{' '}
                          {r.branch && <span className="pill">{r.branch}</span>}{' '}
                          {r.tasks_total > 0 && (
                            <span className="pill">
                              {r.tasks_done}/{r.tasks_total} tasks
                            </span>
                          )}
                          {r.tasks_total === 0 && r.spec_count > 0 && (
                            <span className="pill">{r.spec_count} specs</span>
                          )}
                          {r.has_aidlc && <span className="pill">AI-DLC</span>}
                          {!r.exists && <span className="widget-pill tone-bad">missing</span>}
                        </span>
                        <button
                          type="button"
                          className="app-btn"
                          onClick={() => handleLaunchKiro(r.id, r.name)}
                        >
                          Open
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="health-sub">
                    Add <code>[[repos]]</code> or <code>repo_roots</code> in <code>desk-loader.toml</code> to see Git branch and Kiro/AI-DLC task progress.
                  </p>
                )}
              </div>

              <div className="health-card">
                <h3>Updates (GitHub Releases)</h3>
                <p className="health-metric">
                  v{updateInfo?.current_version ?? workspaceHealth?.version ?? '0.1.0'}
                </p>
                <p className="health-sub">
                  {updateInfo
                    ? updateInfo.update_available
                      ? `New release v${updateInfo.latest_version} available`
                      : `Up to date (latest v${updateInfo.latest_version})`
                    : 'Check GitHub Releases or run scripts/update-desk-loader.ps1 on Windows.'}
                </p>
                <div className="health-actions">
                  <button
                    type="button"
                    className="primary-btn"
                    onClick={handleCheckUpdates}
                    disabled={checkingUpdate}
                  >
                    {checkingUpdate ? 'Checking...' : 'Check for Updates'}
                  </button>
                  {updateInfo?.update_available && (
                    <button
                      type="button"
                      className="app-btn"
                      onClick={() =>
                        invoke('open_url_in_browser', {
                          url: updateInfo.installer_url || updateInfo.release_url,
                        })
                      }
                    >
                      Download v{updateInfo.latest_version}
                    </button>
                  )}
                  <button
                    type="button"
                    className="app-btn"
                    onClick={() => handleReportIssue(false)}
                  >
                    Copy Sanitized Diagnostics
                  </button>
                  <button
                    type="button"
                    className="app-btn"
                    onClick={() => handleReportIssue(true)}
                  >
                    Report GitHub Issue
                  </button>
                </div>
              </div>
            </div>
          </section>
        )}
      </main>

      {paletteOpen && (() => {
        const q = paletteQuery.toLowerCase();
        const paletteRepos = repoStatuses.length > 0 ? repoStatuses : (config?.repos ?? []);
        const items = [
          ...paletteRepos
            .filter((r) => `${r.name} ${r.path} ${r.group || ''}`.toLowerCase().includes(q))
            .map((r) => {
              const rs = repoStatuses.find((s) => s.id === r.id);
              return {
                key: `repo-${r.id}`,
                title: `Kiro: ${r.name}`,
                sub: `${r.path}${rs?.branch ? ` • ${rs.branch}` : ''}${rs?.tasks_total > 0 ? ` • ${rs.tasks_done}/${rs.tasks_total} tasks` : ''}`,
                badges: [rs?.has_aidlc ? 'AI-DLC' : null, r.group || null].filter(Boolean),
                run: () => handleLaunchKiro(r.id, r.name),
              };
            }),
          ...(config?.apps ?? [])
            .filter((a) => `${a.name} ${a.url} ${a.profile || ''}`.toLowerCase().includes(q))
            .map((a) => ({
              key: `app-${a.id}`,
              title: `App: ${a.name}`,
              sub: a.url,
              badges: a.profile ? [`profile: ${a.profile}`] : [],
              run: () => {
                handleLaunchApp(a.id);
                setPaletteOpen(false);
              },
            })),
          ...[
            { label: 'Re-Snap Open Windows to Monitors', run: () => handleApplyLayout(false) },
            { label: 'Tile & Launch All Workspace Apps', run: () => handleApplyLayout(true) },
            { label: 'Focus Mode (Ubuntu + Dashboard)', run: () => handleWorkspaceMode('focus') },
            { label: 'Share-Safe Mode (Hide Slack/Outlook/Music)', run: () => handleWorkspaceMode('screenshare') },
            { label: 'Triage Mode (Show All)', run: () => handleWorkspaceMode('triage') },
            { label: 'Open Health & Updates', run: () => { setHealthView(true); refreshHealth(); } },
            { label: 'Report Issue (Sanitized Diagnostics)', run: () => handleReportIssue(true) },
            { label: 'Copy Sanitized Diagnostics', run: () => handleReportIssue(false) },
          ]
            .filter((act) => act.label.toLowerCase().includes(q))
            .map((act) => ({
              key: act.label,
              title: act.label,
              sub: '',
              badges: ['Action'],
              run: () => {
                act.run();
                setPaletteOpen(false);
              },
            })),
        ];
        const activeIdx = items.length ? Math.min(paletteIndex, items.length - 1) : 0;

        return (
          <div
            className="palette-backdrop"
            onClick={() => setPaletteOpen(false)}
            role="dialog"
            aria-modal="true"
            aria-label="Command Palette"
          >
            <div className="palette-modal" onClick={(e) => e.stopPropagation()}>
              <input
                ref={paletteInputRef}
                type="text"
                className="palette-input"
                value={paletteQuery}
                onChange={(e) => {
                  setPaletteQuery(e.target.value);
                  setPaletteIndex(0);
                }}
                onKeyDown={(e) => {
                  if (!items.length) return;
                  if (e.key === 'ArrowDown') {
                    e.preventDefault();
                    setPaletteIndex((activeIdx + 1) % items.length);
                  } else if (e.key === 'ArrowUp') {
                    e.preventDefault();
                    setPaletteIndex((activeIdx - 1 + items.length) % items.length);
                  } else if (e.key === 'Enter') {
                    e.preventDefault();
                    items[activeIdx]?.run();
                  }
                }}
                placeholder="Search Kiro repos, WebView apps, or workspace actions..."
              />
              <div className="palette-list">
                {items.map((item, idx) => (
                  <button
                    key={item.key}
                    type="button"
                    className={`palette-item ${idx === activeIdx ? 'active' : ''}`}
                    onMouseEnter={() => setPaletteIndex(idx)}
                    onClick={item.run}
                  >
                    <span>
                      <strong>{item.title}</strong>
                      {item.sub && <small>{item.sub}</small>}
                    </span>
                    {item.badges.length > 0 && (
                      <span>
                        {item.badges.map((b) => (
                          <span key={b} className="pill">{b}</span>
                        ))}
                      </span>
                    )}
                  </button>
                ))}
              </div>
            </div>
          </div>
        );
      })()}

      <footer className="status-bar">
        <span>
          {monitors.length
            ? monitors
                .map((m) => `M${m.index + 1}: ${m.width}x${m.height}${m.is_portrait ? ' (Portrait)' : ''}`)
                .join('  |  ')
            : 'Single-monitor fallback'}
        </span>
        <span className="status-right">
          {statusWidget && (
            <span className={`widget-pill tone-${statusWidget.tone || 'neutral'}`} title={statusWidget.detail || ''}>
              {statusWidget.label}: {statusWidget.value}
            </span>
          )}
          {updateInfo?.update_available && (
            <span className="widget-pill tone-warn">Update v{updateInfo.latest_version}</span>
          )}
          <span>
            {usage
              ? `Focus: ${formatDuration(usage.deep_work_sec)} | Comms: ${formatDuration(usage.comms_sec)} | ${usage.switches} switches`
              : statusMsg || 'WSL bridge :47890 ready'}
          </span>
        </span>
      </footer>
    </div>
  );
}
