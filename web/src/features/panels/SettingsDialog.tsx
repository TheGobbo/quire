import { Check, Copy, Download, ExternalLink, Palette, RefreshCw, Trash2, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import {
  buildDiagnosticReport,
  buildGithubIssueDiagnostics,
  type DiagnosticReportInput,
} from '@/client/diagnosticReport';
import type { MemoryProfile, RuntimeInfo } from '@/client/types';
import {
  APP_VERSION,
  buildGithubIssueUrl,
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  type ReleaseManifest,
} from '@/client/version';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { ACCENT_PRESETS, customAccentHex, makeCustomAccent } from '@/theme/accents';
import { type ThemePreference, useTheme } from '@/theme/ThemeProvider';
import { QBadge, QButton, QDialog, QSegmentedControl, QSelect, QSeparator, scrollElementIntoContainer } from '@/ui';
import styles from './SettingsDialog.module.css';

type McpProviderId = 'codex' | 'antigravity' | 'claude' | 'json';

const LOOPBACK_HOSTS = new Set(['localhost', '127.0.0.1', '::1', '[::1]']);
const AUTH_TOKEN_PLACEHOLDER = '<YOUR_TOKEN>';

export function isLoopbackHostname(hostname: string): boolean {
  return LOOPBACK_HOSTS.has(hostname.trim().toLowerCase());
}

export interface McpConnectionConfig {
  mcpUrl: string;
  authRequired: boolean;
  codexCmd: string;
  codexToml: string;
  antigravityJson: string;
  claudeCmd: string;
  mcpJsonSnippet: string;
}

export function buildMcpConnectionConfig(
  runtime: Pick<RuntimeInfo, 'localMcpUrl' | 'lanMcpUrl' | 'authRequired'> | null | undefined,
  hostname: string,
): McpConnectionConfig {
  const useLanUrl = Boolean(runtime?.lanMcpUrl) && !isLoopbackHostname(hostname);
  const mcpUrl =
    (useLanUrl ? runtime?.lanMcpUrl : runtime?.localMcpUrl) ?? 'http://127.0.0.1:7420/mcp';
  const authRequired = Boolean(runtime?.authRequired);
  const authHeaderValue = `Bearer ${AUTH_TOKEN_PLACEHOLDER}`;

  const codexCmd = `codex mcp add quire --url ${mcpUrl}`;
  const codexToml = authRequired
    ? `[mcp_servers.quire]\nurl = "${mcpUrl}"\nhttp_headers = { Authorization = "${authHeaderValue}" }`
    : `[mcp_servers.quire]\nurl = "${mcpUrl}"`;
  const antigravityJson = JSON.stringify(
    {
      mcpServers: {
        quire: authRequired
          ? {
              serverUrl: mcpUrl,
              headers: {
                Authorization: authHeaderValue,
              },
            }
          : {
              serverUrl: mcpUrl,
            },
      },
    },
    null,
    2,
  );
  const claudeCmd = authRequired
    ? `claude mcp add --transport http --header "Authorization: ${authHeaderValue}" quire ${mcpUrl}`
    : `claude mcp add --transport http quire ${mcpUrl}`;
  const mcpJsonSnippet = JSON.stringify(
    {
      mcpServers: {
        quire: authRequired
          ? {
              url: mcpUrl,
              headers: {
                Authorization: authHeaderValue,
              },
            }
          : {
              url: mcpUrl,
            },
      },
    },
    null,
    2,
  );

  return {
    mcpUrl,
    authRequired,
    codexCmd,
    codexToml,
    antigravityJson,
    claudeCmd,
    mcpJsonSnippet,
  };
}

const STARTER_THEME_CSS = `/* Quire Custom Theme Starter
 * Override Studio design tokens for light (:root) or dark (:root[data-theme='dark']).
 * Hover, subtle tint, and focus tokens derive automatically in OKLCH from --q-accent
 * (and --q-accent-fill in dark mode).
 */
:root {
  /* Accent & interactive ink (Garnet default) */
  --q-accent: #83291d;
  /* --q-danger: #9b1c13; */

  /* Surfaces */
  /* --q-bg-chrome: #f3eee5; */
  /* --q-bg-workbench: #e8e1d3; */
  /* --q-bg-surface: #fffefb; */
}

:root[data-theme='dark'] {
  /* Dark mode uses a lighter ink accent and a deeper filled-control accent. */
  --q-accent: #f6a27e;
  --q-accent-fill: #ad4129;
  /* --q-danger: #ff968c; */
  /* --q-danger-fill: #b42b22; */

  /* Surfaces */
  /* --q-bg-chrome: #1e1915; */
  /* --q-bg-workbench: #15110e; */
  /* --q-bg-surface: #2c251f; */
}
`;

export function SettingsDialog() {
  const { t, tp, formatDate, locale, locales, setLocale } = useI18n();
  const { preference, resolved, setPreference, accent, setAccent } = useTheme();
  const {
    runtime,
    structure,
    compileState,
    settingsOpen,
    setSettingsOpen,
    setRoute,
    pushToast,
    problemLog,
    clearProblemLog,
    getTraces,
    settingsFocus,
    setSettingsFocus,
    memoryProfile,
    setMemoryProfile,
    maxCompilePagesOverride,
    setMaxCompilePagesOverride,
    saveCustomThemeCss,
    deleteCustomThemeCss,
    setLatestRelease,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    structure: s.structure,
    compileState: s.compileState,
    settingsOpen: s.settingsOpen,
    setSettingsOpen: s.setSettingsOpen,
    setRoute: s.setRoute,
    pushToast: s.pushToast,
    problemLog: s.problemLog,
    clearProblemLog: s.clearProblemLog,
    getTraces: s.getTraces,
    settingsFocus: s.settingsFocus,
    setSettingsFocus: s.setSettingsFocus,
    memoryProfile: s.memoryProfile,
    setMemoryProfile: s.setMemoryProfile,
    maxCompilePagesOverride: s.maxCompilePagesOverride,
    setMaxCompilePagesOverride: s.setMaxCompilePagesOverride,
    saveCustomThemeCss: s.saveCustomThemeCss,
    deleteCustomThemeCss: s.deleteCustomThemeCss,
    setLatestRelease: s.setLatestRelease,
  }));

  const themeFileInputRef = useRef<HTMLInputElement | null>(null);
  const cachedTracesRef = useRef<{ ready: boolean; value: unknown }>({
    ready: false,
    value: undefined,
  });
  const [mcpProvider, setMcpProvider] = useState<McpProviderId>('codex');
  const [themeBusy, setThemeBusy] = useState(false);

  const [checking, setChecking] = useState(false);
  const [updateState, setUpdateState] = useState<
    | { kind: 'idle' }
    | { kind: 'up_to_date'; latest: string }
    | { kind: 'available'; manifest: ReleaseManifest }
    | { kind: 'error'; message: string }
  >({ kind: 'idle' });
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  // One timer owns the copied tick: a repeat copy restarts it, and unmount cancels it.
  const flashCopied = (key: string) => {
    if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    setCopiedKey(key);
    copiedTimerRef.current = window.setTimeout(() => {
      copiedTimerRef.current = null;
      setCopiedKey(null);
    }, 1800);
  };
  useEffect(
    () => () => {
      if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    },
    [],
  );

  const isNative = runtime?.mode === 'local_native';
  const canEditThemeCss = Boolean(isNative && runtime?.capabilities.canShutdown);
  // Served over --lan, only the host machine may raise the compile limit; the select then
  // shows the server default, which is the limit in force.
  const compileLimitLocked = isNative && !runtime?.capabilities.canOverrideCompileLimit;
  const effectiveCompileLimit = compileLimitLocked ? null : maxCompilePagesOverride;
  const currentVersion = runtime?.version ?? APP_VERSION;
  const customHex = customAccentHex(accent);
  const {
    mcpUrl,
    authRequired: mcpAuthRequired,
    codexCmd,
    codexToml,
    antigravityJson,
    claudeCmd,
    mcpJsonSnippet,
  } = buildMcpConnectionConfig(
    runtime,
    typeof window !== 'undefined' ? window.location.hostname : '127.0.0.1',
  );

  const handleDownloadThemeTemplate = () => {
    const url = URL.createObjectURL(new Blob([STARTER_THEME_CSS], { type: 'text/css' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = 'theme.css';
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 4000);
  };

  const handleUploadThemeCss = async (file: File) => {
    setThemeBusy(true);
    try {
      const text = await file.text();
      await saveCustomThemeCss(text);
    } finally {
      setThemeBusy(false);
    }
  };

  const handleResetThemeCss = async () => {
    setThemeBusy(true);
    try {
      await deleteCustomThemeCss();
    } finally {
      setThemeBusy(false);
    }
  };

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      flashCopied(key);
      pushToast('ok', t('common.copied'));
    } catch {
      pushToast('warn', t('settings.clipboardUnavailable'));
    }
  };

  // Opening from an error toast's "Details" scrolls straight to Diagnostics.
  useEffect(() => {
    if (!settingsOpen || settingsFocus !== 'diagnostics') return;
    const frame = window.requestAnimationFrame(() => {
      const target = document.querySelector('[data-testid="settings-diagnostics"]');
      if (target) {
        scrollElementIntoContainer(target, { block: 'start', behavior: 'smooth' });
      }
      setSettingsFocus(null);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [settingsOpen, settingsFocus, setSettingsFocus]);

  // Pre-fetch privacy-safe engine traces while Settings is open so clicking "Report Issue on
  // GitHub" can open the prefilled form synchronously within the user click gesture.
  useEffect(() => {
    if (!settingsOpen) {
      cachedTracesRef.current = { ready: false, value: undefined };
      return;
    }
    let cancelled = false;
    cachedTracesRef.current = { ready: false, value: undefined };
    void getTraces(false).then(
      (value) => {
        if (!cancelled) cachedTracesRef.current = { ready: true, value };
      },
      () => {
        if (!cancelled) cachedTracesRef.current = { ready: true, value: null };
      },
    );
    return () => {
      cancelled = true;
    };
  }, [settingsOpen, runtime, structure, problemLog, compileState, getTraces]);

  const importWarningCount =
    (structure?.import_warnings?.length ?? 0) + (structure?.warnings?.length ?? 0);

  const buildReportInput = (traces: unknown): DiagnosticReportInput => ({
    runtime,
    structure,
    problems: problemLog,
    traces: traces ?? '(engine traces unavailable: the engine did not answer)',
    now: new Date(),
    userAgent: navigator.userAgent,
    locale,
  });

  const makeReport = async () => buildDiagnosticReport(buildReportInput(await getTraces(false)));

  const handleCopyReport = async () => {
    const report = await makeReport();
    try {
      await navigator.clipboard.writeText(report);
      flashCopied('report');
      pushToast('ok', t('settings.reportCopied'));
    } catch {
      pushToast('warn', t('settings.clipboardUnavailable'));
    }
  };

  const handleSaveReport = async () => {
    const report = await makeReport();
    const url = URL.createObjectURL(new Blob([report], { type: 'text/plain' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = `quire-diagnostics-${new Date().toISOString().replace(/[:.]/g, '-')}.txt`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 5000);
  };

  // Synchronous click handler: always opens within the user gesture so browser popup blockers
  // never drop the tab when the engine is busy compiling.
  const handleReportOnGithub = () => {
    const traces = cachedTracesRef.current.ready
      ? cachedTracesRef.current.value
      : '(engine traces pending: engine was busy; use Copy Report once current work finishes)';
    const diagnostics = buildGithubIssueDiagnostics(buildReportInput(traces));
    const { url, truncated } = buildGithubIssueUrl(undefined, {
      version: currentVersion,
      runtime: isNative ? 'Local Native' : 'Browser (WASM)',
      environment: navigator.userAgent,
      diagnostics,
    });
    const a = document.createElement('a');
    a.href = url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    document.body.appendChild(a);
    a.click();
    a.remove();
    pushToast(
      'ok',
      t(truncated ? 'settings.githubIssueOpenedTruncated' : 'settings.githubIssueOpened'),
    );
  };

  const handleCheckUpdates = async () => {
    setChecking(true);
    try {
      const url = isNative ? DEFAULT_RELEASE_MANIFEST_URL : '/release.json';
      const manifest = await fetchReleaseManifest(url);
      setLatestRelease(manifest);
      if (compareCalVer(currentVersion, manifest.version) < 0) {
        setUpdateState({ kind: 'available', manifest });
      } else {
        setUpdateState({ kind: 'up_to_date', latest: manifest.version });
      }
    } catch (err) {
      const raw = err instanceof Error ? err.message : String(err);
      const friendly = /Failed to fetch|NetworkError|Load failed/i.test(raw)
        ? t('settings.updateOffline')
        : raw;
      setUpdateState({
        kind: 'error',
        message: friendly,
      });
    } finally {
      setChecking(false);
    }
  };

  return (
    <QDialog
      open={settingsOpen}
      onOpenChange={setSettingsOpen}
      title={t('settings.title')}
      wide
      testId="settings-dialog"
      footer={
        <QButton variant="primary" size="sm" onClick={() => setSettingsOpen(false)}>
          {t('common.close')}
        </QButton>
      }
    >
      <div className={styles.stack}>
        {/* Runtime Mode */}
        <section className={styles.section}>
          <div className={studioStyles.blockCardHeader}>
            <h3 className={studioStyles.optSectionTitle}>{t('settings.runtime')}</h3>
            <QBadge tone={isNative ? 'ok' : 'accent'}>
              {isNative ? t('settings.runtimeNative') : t('settings.runtimeBrowser')}
            </QBadge>
          </div>
          {!isNative && (
            <div className={`${studioStyles.banner} ${studioStyles.bannerWarn}`}>
              <span className={styles.bannerText}>{t('settings.browserDisclaimer')}</span>
              <QButton
                variant="primary"
                size="xs"
                icon={<Download size={13} />}
                onClick={() => {
                  setSettingsOpen(false);
                  setRoute('download');
                }}
              >
                {t('file.downloadNative')}
              </QButton>
            </div>
          )}
        </section>

        <QSeparator />

        {/* Appearance & Language */}
        <section className={studioStyles.formGrid}>
          <div className={styles.sectionTight}>
            <h3 className={studioStyles.optSectionTitle}>{t('settings.appearance')}</h3>
            <div>
              <QSegmentedControl<ThemePreference>
                value={preference}
                ariaLabel={t('settings.appearance')}
                testId="settings-theme-control"
                options={[
                  { value: 'light', label: t('settings.themeLight') },
                  { value: 'dark', label: t('settings.themeDark') },
                  { value: 'system', label: t('settings.themeSystem') },
                ]}
                onChange={setPreference}
              />
            </div>

            <div className={styles.accentRow}>
              <span className={studioStyles.optLabel}>{t('settings.accent')}</span>
              <div
                className={styles.swatchGroup}
                role="group"
                aria-label={t('settings.accent')}
                data-testid="settings-accent-group"
              >
                {ACCENT_PRESETS.map((preset) => {
                  const selected = accent === preset.id;
                  const label = t(preset.labelKey);
                  return (
                    <button
                      key={preset.id}
                      type="button"
                      aria-pressed={selected}
                      aria-label={label}
                      data-q-tip={label}
                      data-testid={`settings-accent-${preset.id}`}
                      className={`${styles.swatch} ${selected ? styles.swatchActive : ''}`}
                      style={{ background: resolved === 'dark' ? preset.darkFill : preset.light }}
                      onClick={() => setAccent(preset.id)}
                    >
                      {selected && <Check size={12} color="var(--q-ink-on-accent)" aria-hidden="true" />}
                    </button>
                  );
                })}
                <label
                  className={`${styles.customWell} ${customHex ? `${styles.customWellActive} ${styles.swatchActive}` : ''}`}
                  data-q-tip={t('settings.accentCustomTip')}
                >
                  <input
                    type="color"
                    className={styles.customInput}
                    value={customHex ?? (resolved === 'dark' ? ACCENT_PRESETS[0].darkFill : ACCENT_PRESETS[0].light)}
                    aria-label={t('settings.accentCustom')}
                    data-testid="settings-accent-custom"
                    onChange={(e) => {
                      setAccent(makeCustomAccent(e.target.value));
                    }}
                  />
                  {customHex ? (
                    <Check size={12} color="var(--q-ink-on-accent)" aria-hidden="true" />
                  ) : (
                    <Palette size={12} aria-hidden="true" />
                  )}
                </label>
              </div>
              {runtime?.customThemeCssPresent && (
                <span
                  className={studioStyles.optHint}
                  data-testid="settings-accent-theme-override-hint"
                >
                  {t('settings.accentThemeOverrideHint')}
                </span>
              )}
            </div>
          </div>

          <div className={styles.sectionTight}>
            <h3 className={studioStyles.optSectionTitle}>{t('settings.language')}</h3>
            <QSelect
              value={locale}
              ariaLabel={t('settings.language')}
              testId="settings-locale-select"
              options={locales.map((l) => ({ value: l.code, label: l.label }))}
              onChange={(code) => void setLocale(code)}
            />
          </div>
        </section>

        <QSeparator />

        {/* Memory & Performance tradeoff */}
        <section className={styles.section}>
          <h3 className={studioStyles.optSectionTitle}>{t('settings.memoryTitle')}</h3>
          <div>
            <QSegmentedControl<MemoryProfile>
              value={memoryProfile}
              ariaLabel={t('settings.memoryTitle')}
              testId="settings-memory-profile"
              options={[
                {
                  value: 'low_memory',
                  label: t('settings.memoryLow'),
                  title: t('settings.memoryLowHint'),
                  testId: 'memory-profile-low',
                },
                {
                  value: 'balanced',
                  label: t('settings.memoryBalanced'),
                  title: t('settings.memoryBalancedHint'),
                  testId: 'memory-profile-balanced',
                },
                {
                  value: 'fast',
                  label: t('settings.memoryFast'),
                  title: t('settings.memoryFastHint'),
                  testId: 'memory-profile-fast',
                },
              ]}
              onChange={setMemoryProfile}
            />
          </div>

          <div className={styles.fieldBlock}>
            <QSelect<string>
              label={t('settings.compileLimitTitle')}
              ariaLabel={t('settings.compileLimitTitle')}
              value={effectiveCompileLimit === null ? 'default' : String(effectiveCompileLimit)}
              disabled={compileLimitLocked}
              title={compileLimitLocked ? t('settings.compileLimitLanRestricted') : undefined}
              testId="settings-compile-limit"
              options={[
                {
                  value: 'default',
                  label:
                    memoryProfile === 'low_memory'
                      ? t('settings.compileLimitDefaultLow')
                      : t('settings.compileLimitDefault'),
                },
                { value: '3000', label: t('settings.compileLimit3000') },
                { value: '5000', label: t('settings.compileLimit5000') },
                { value: '0', label: t('settings.compileLimitUnlimited') },
              ]}
              onChange={(val) => {
                if (val === 'default') void setMaxCompilePagesOverride(null);
                else void setMaxCompilePagesOverride(Number(val));
              }}
            />
            {effectiveCompileLimit !== null && (
              <div
                className={`${studioStyles.banner} ${studioStyles.bannerWarn}`}
                data-testid="settings-compile-limit-warning"
              >
                <span className={styles.bannerText}>
                  {isNative
                    ? t('settings.compileLimitWarnNative')
                    : t('settings.compileLimitWarnWasm')}
                </span>
              </div>
            )}
          </div>
        </section>

        {/* Custom Theme CSS (Local Native) */}
        {isNative && (
          <>
            <QSeparator />
            <section className={styles.section} data-testid="settings-custom-theme">
              <div className={studioStyles.blockCardHeader}>
                <div className={studioStyles.ribbonRow}>
                  <h3 className={studioStyles.optSectionTitle}>{t('settings.customTheme')}</h3>
                  <QBadge tone={runtime.customThemeCssPresent ? 'ok' : 'neutral'}>
                    {runtime.customThemeCssPresent ? t('settings.themeActive') : t('settings.themeDefault')}
                  </QBadge>
                </div>
                {canEditThemeCss && (
                  <div className={studioStyles.ribbonRow}>
                    <input
                      ref={themeFileInputRef}
                      type="file"
                      accept=".css,text/css"
                      className={styles.hiddenInput}
                      data-testid="settings-theme-file-input"
                      onChange={(e) => {
                        const f = e.target.files?.[0];
                        if (f) void handleUploadThemeCss(f);
                        e.currentTarget.value = '';
                      }}
                    />
                    <QButton
                      variant="secondary"
                      size="xs"
                      icon={<Upload size={12} />}
                      busy={themeBusy}
                      title={t('settings.themeUploadTip')}
                      testId="settings-upload-theme-css"
                      onClick={() => themeFileInputRef.current?.click()}
                    >
                      {t('settings.themeUpload')}
                    </QButton>
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<Download size={12} />}
                      title={t('settings.themeTemplateTip')}
                      testId="settings-download-theme-template"
                      onClick={handleDownloadThemeTemplate}
                    >
                      {t('settings.themeTemplate')}
                    </QButton>
                    {runtime.customThemeCssPresent && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<Trash2 size={12} />}
                        disabled={themeBusy}
                        title={t('settings.themeResetTip')}
                        testId="settings-reset-theme-css"
                        onClick={() => void handleResetThemeCss()}
                      >
                        {t('settings.themeReset')}
                      </QButton>
                    )}
                  </div>
                )}
              </div>
              <span className={studioStyles.optHint}>
                {canEditThemeCss
                  ? runtime.customThemeCssPresent
                    ? t('settings.customThemePresent', {
                        path: runtime.customThemeCssPath ?? 'theme.css',
                      })
                    : t('settings.customThemeHint', {
                        path: runtime.customThemeCssPath ?? '~/.local/share/quire/theme.css',
                      })
                  : t('settings.customThemeLanRestricted')}
              </span>
            </section>
          </>
        )}

        {/* Local MCP Server */}
        {isNative && (
          <>
            <QSeparator />
            <section className={styles.section} data-testid="settings-mcp-section">
              <div className={studioStyles.blockCardHeader}>
                <h3 className={studioStyles.optSectionTitle}>{t('settings.mcpTitle')}</h3>
                <div className={studioStyles.ribbonRow}>
                  <QButton
                    variant="ghost"
                    size="xs"
                    testId="settings-copy-mcp-url"
                    icon={copiedKey === 'url' ? <Check size={12} /> : <Copy size={12} />}
                    onClick={() => void copyText('url', mcpUrl)}
                  >
                    {t('settings.copyMcpUrl')}
                  </QButton>
                  <QButton
                    variant="primary"
                    size="xs"
                    testId="settings-copy-mcp-snippet"
                    icon={copiedKey === mcpProvider ? <Check size={12} /> : <Copy size={12} />}
                    onClick={() => {
                      const snippet =
                        mcpProvider === 'codex'
                          ? mcpAuthRequired
                            ? codexToml
                            : codexCmd
                          : mcpProvider === 'antigravity'
                            ? antigravityJson
                            : mcpProvider === 'claude'
                              ? claudeCmd
                              : mcpJsonSnippet;
                      void copyText(mcpProvider, snippet);
                    }}
                  >
                    {mcpProvider === 'codex'
                      ? mcpAuthRequired
                        ? t('settings.copyConfig')
                        : t('settings.copyCodexCli')
                      : mcpProvider === 'claude'
                        ? t('settings.copyClaudeCmd')
                        : t('settings.copyConfig')}
                  </QButton>
                </div>
              </div>

              <div>
                <QSegmentedControl<McpProviderId>
                  value={mcpProvider}
                  ariaLabel={t('settings.mcpProviderAria')}
                  testId="settings-mcp-provider"
                  onChange={setMcpProvider}
                  options={[
                    { value: 'codex', label: t('settings.mcpProviderCodex'), testId: 'mcp-provider-codex' },
                    {
                      value: 'antigravity',
                      label: t('settings.mcpProviderAntigravity'),
                      testId: 'mcp-provider-antigravity',
                    },
                    { value: 'claude', label: t('settings.mcpProviderClaude'), testId: 'mcp-provider-claude' },
                    { value: 'json', label: t('settings.mcpProviderJson'), testId: 'mcp-provider-json' },
                  ]}
                />
              </div>

              {mcpProvider === 'codex' && (
                <>
                  <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
                    {codexCmd}
                  </pre>
                  <span className={studioStyles.optHint}>{t('settings.mcpCodexTomlHint')}</span>
                  <pre className={styles.codeBlock}>{codexToml}</pre>
                </>
              )}

              {mcpProvider === 'antigravity' && (
                <>
                  <span className={studioStyles.optHint}>
                    {t('settings.mcpAntigravityHint')}
                  </span>
                  <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
                    {antigravityJson}
                  </pre>
                </>
              )}

              {mcpProvider === 'claude' && (
                <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
                  {claudeCmd}
                </pre>
              )}

              {mcpProvider === 'json' && (
                <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
                  {mcpJsonSnippet}
                </pre>
              )}

              {mcpAuthRequired && (
                <span className={studioStyles.optHint} data-testid="settings-mcp-auth-hint">
                  {t('settings.mcpAuthTokenHint')}
                </span>
              )}
            </section>
          </>
        )}

        <QSeparator />

        {/* Diagnostics: copyable report for failed imports / compiles */}
        <section className={styles.sectionTight} data-testid="settings-diagnostics">
          <div className={studioStyles.blockCardHeader}>
            <h3 className={studioStyles.optSectionTitle}>{t('settings.diagnostics')}</h3>
            <div className={styles.actionsRow}>
              <QButton
                variant="primary"
                size="xs"
                testId="settings-copy-report"
                icon={copiedKey === 'report' ? <Check size={13} /> : <Copy size={13} />}
                onClick={() => void handleCopyReport()}
              >
                {t('settings.copyReport')}
              </QButton>
              <QButton
                variant="secondary"
                size="xs"
                testId="settings-save-report"
                icon={<Download size={13} />}
                onClick={() => void handleSaveReport()}
              >
                {t('settings.saveReport')}
              </QButton>
              <QButton
                variant="secondary"
                size="xs"
                testId="settings-github-issues"
                title={t('settings.reportOnGithubTip')}
                icon={<ExternalLink size={13} />}
                onClick={handleReportOnGithub}
              >
                {t('settings.reportOnGithub')}
              </QButton>
            </div>
          </div>
          <div className={styles.metaText}>{t('settings.diagnosticsHint')}</div>

          <div className={styles.metaText}>
            {problemLog.length > 0
              ? tp('settings.diagnosticsCount', problemLog.length)
              : t('settings.diagnosticsEmpty')}
            {importWarningCount > 0 && <> · {tp('settings.diagnosticsWarnings', importWarningCount)}</>}
          </div>

          {problemLog.length > 0 && (
            <div className={styles.diffList} data-testid="settings-problem-log">
              {problemLog.slice(0, 8).map((p) => (
                <div key={p.id} className={styles.diffItem}>
                  <span>
                    <span className="q-mono">{formatDate(Math.floor(p.at / 1000))}</span>
                    {p.context ? ` · ${p.context}` : ''}
                  </span>
                  <strong>{p.message}</strong>
                  <details>
                    <summary>{t('settings.diagnosticsEngineText')}</summary>
                    <pre className={`${styles.codeBlock} ${styles.codeBlockWrap}`}>{p.raw}</pre>
                  </details>
                </div>
              ))}
              <div>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<Trash2 size={13} />}
                  testId="settings-clear-problems"
                  onClick={clearProblemLog}
                >
                  {t('settings.clearProblems')}
                </QButton>
              </div>
            </div>
          )}
        </section>

        <QSeparator />

        {/* Version & Explicit Check for Updates */}
        <section className={styles.section}>
          <div className={studioStyles.blockCardHeader}>
            <div>
              <h3 className={studioStyles.optSectionTitle}>{t('settings.versionTitle')}</h3>
              <div className={styles.metaText}>
                {t('settings.currentVersion', { version: currentVersion })} · {t('settings.noPhoneHome')}
              </div>
            </div>
            <QButton
              variant="secondary"
              size="sm"
              disabled={checking}
              testId="settings-check-updates"
              icon={<RefreshCw size={13} />}
              onClick={() => void handleCheckUpdates()}
            >
              {checking ? t('settings.checkingUpdates') : t('settings.checkUpdates')}
            </QButton>
          </div>

          {updateState.kind === 'up_to_date' && (
            <div className={studioStyles.diagRow} data-testid="settings-update-result">
              <span>{t('settings.upToDateShort')}</span>
              <QBadge tone="ok">{updateState.latest}</QBadge>
            </div>
          )}

          {updateState.kind === 'available' && (
            <div
              className={`${studioStyles.banner} ${studioStyles.bannerWarn}`}
              data-testid="settings-update-result"
            >
              <span>
                {isNative
                  ? t('settings.updateAvailable', {
                      latest: updateState.manifest.version,
                      current: currentVersion,
                    })
                  : t('settings.desktopReleaseAvailable', {
                      latest: updateState.manifest.version,
                    })}
              </span>
              <QButton
                variant="primary"
                size="xs"
                onClick={() => {
                  setSettingsOpen(false);
                  setRoute('download');
                }}
              >
                {t('common.download')}
              </QButton>
            </div>
          )}

          {updateState.kind === 'error' && (
            <div className={studioStyles.diagRow} data-testid="settings-update-result">
              <span className={styles.errorText}>
                {t('settings.updateError', { error: updateState.message })}
              </span>
            </div>
          )}
        </section>
      </div>
    </QDialog>
  );
}
