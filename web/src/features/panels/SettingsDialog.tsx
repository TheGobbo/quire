import { Check, Copy, Download, ExternalLink, RefreshCw, Trash2, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import {
  buildDiagnosticReport,
  buildGithubIssueDiagnostics,
  type DiagnosticReportInput,
  splitStructureWarnings,
} from '@/client/diagnosticReport';
import type { RuntimeInfo } from '@/client/types';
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
import {
  ACCENT_PRESETS,
  type AccentPresetId,
  customAccentHex,
  DEFAULT_ACCENT_PRESET,
  makeCustomAccent,
} from '@/theme/accents';
import { useTheme } from '@/theme/ThemeProvider';
import { QBadge, QButton, QOptionsDialog, QSwatchPicker } from '@/ui';
import {
  buildSettingsDialogSections,
  SETTINGS_FOCUS_SELECTORS,
  settingsCompileLimitChoice,
  settingsCompileLimitOverride,
  type SettingsDialogValues,
  type SettingsMcpProvider,
} from './settingsDialog.options';
import styles from './SettingsDialog.module.css';

export interface McpConnectionConfig {
  mcpUrl: string;
  codexCmd: string;
  codexToml: string;
  antigravityJson: string;
  claudeCmd: string;
  mcpJsonSnippet: string;
}

export function buildMcpConnectionConfig(
  runtime: Pick<RuntimeInfo, 'localMcpUrl'> | null | undefined,
): McpConnectionConfig {
  const mcpUrl = runtime?.localMcpUrl ?? 'http://127.0.0.1:7420/mcp';

  const codexCmd = `codex mcp add quire --url ${mcpUrl}`;
  const codexToml = `[mcp_servers.quire]\nurl = "${mcpUrl}"`;
  const antigravityJson = JSON.stringify(
    {
      mcpServers: {
        quire: {
          serverUrl: mcpUrl,
        },
      },
    },
    null,
    2,
  );
  const claudeCmd = `claude mcp add --transport http quire ${mcpUrl}`;
  const mcpJsonSnippet = JSON.stringify(
    {
      mcpServers: {
        quire: {
          url: mcpUrl,
        },
      },
    },
    null,
    2,
  );

  return {
    mcpUrl,
    codexCmd,
    codexToml,
    antigravityJson,
    claudeCmd,
    mcpJsonSnippet,
  };
}

export const STARTER_THEME_CSS = `/* Quire Custom Theme Starter
 * Override Studio design tokens for light (:root) or dark (:root[data-theme='dark']).
 * Hover and subtle tint tokens derive automatically in OKLCH from --q-accent
 * and --q-accent-fill.
 */
:root {
  /* Accent ink & filled controls */
  --q-accent: ${DEFAULT_ACCENT_PRESET.light};
  --q-accent-fill: ${DEFAULT_ACCENT_PRESET.lightFill};
  /* --q-danger: #9a124a; */

  /* Surfaces */
  /* --q-bg-chrome: #f4ece4; */
  /* --q-bg-workbench: #e2d8cf; */
  /* --q-bg-surface: #f8f0e9; */
}

:root[data-theme='dark'] {
  /* Dark mode uses a lighter ink accent and a deeper filled-control accent. */
  --q-accent: ${DEFAULT_ACCENT_PRESET.dark};
  --q-accent-fill: ${DEFAULT_ACCENT_PRESET.darkFill};
  /* --q-danger: #fc93ae; */
  /* --q-danger-fill: #b31450; */

  /* Surfaces */
  /* --q-bg-chrome: #332e29; */
  /* --q-bg-workbench: #3d3833; */
  /* --q-bg-surface: #39342f; */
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
    setFormatGuideOpen,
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
    projectGen,
    themeWrite,
    setCustomThemeCss,
    latestRelease,
    setLatestRelease,
    autoCheckUpdates,
    setAutoCheckUpdates,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    structure: s.structure,
    compileState: s.compileState,
    settingsOpen: s.settingsOpen,
    setSettingsOpen: s.setSettingsOpen,
    setFormatGuideOpen: s.setFormatGuideOpen,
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
    projectGen: s.projectGen,
    themeWrite: s.themeWrite,
    setCustomThemeCss: s.setCustomThemeCss,
    latestRelease: s.latestRelease,
    setLatestRelease: s.setLatestRelease,
    autoCheckUpdates: s.autoCheckUpdates,
    setAutoCheckUpdates: s.setAutoCheckUpdates,
  }));

  const themeFileInputRef = useRef<HTMLInputElement | null>(null);
  const cachedTracesRef = useRef<{ ready: boolean; value: unknown }>({
    ready: false,
    value: undefined,
  });
  const [mcpProvider, setMcpProvider] = useState<SettingsMcpProvider>('codex');
  const [clearingTraces, setClearingTraces] = useState(false);

  const [checking, setChecking] = useState(false);
  const [updateState, setUpdateState] = useState<
    | { kind: 'idle' }
    | { kind: 'up_to_date'; latest: string }
    | { kind: 'available'; manifest: ReleaseManifest }
    | { kind: 'error' }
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
  const currentVersion = runtime?.version ?? APP_VERSION;
  const customHex = customAccentHex(accent);
  const { mcpUrl, codexCmd, codexToml, antigravityJson, claudeCmd, mcpJsonSnippet } =
    buildMcpConnectionConfig(runtime);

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

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      flashCopied(key);
      pushToast('ok', t('common.copied'));
    } catch {
      pushToast('warn', t('settings.clipboardUnavailable'));
    }
  };

  // Opening on a section (an error toast's "Details", "Raise limit") reveals it through
  // `revealSelector`; the request is spent once the dialog has rendered with it.
  useEffect(() => {
    if (!settingsOpen || settingsFocus === null) return;
    const frame = window.requestAnimationFrame(() => setSettingsFocus(null));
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

  const importWarningCount = structure ? splitStructureWarnings(structure).warnings.length : 0;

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

  const handleClearTraces = async () => {
    setClearingTraces(true);
    try {
      await getTraces(true);
      cachedTracesRef.current = { ready: true, value: [] };
      pushToast('ok', t('settings.tracesCleared'));
    } finally {
      setClearingTraces(false);
    }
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
    } catch {
      // Offline, a timeout, an HTTP error, and a malformed manifest all mean the same to the
      // user: no current release could be read. The raw error is English and stays out.
      setUpdateState({ kind: 'error' });
    } finally {
      setChecking(false);
    }
  };


  const values: SettingsDialogValues = {
    theme: preference,
    locale,
    memoryProfile,
    compileLimit: settingsCompileLimitChoice(maxCompilePagesOverride),
    autoCheckUpdates,
    mcpProvider,
  };

  const handleChange = (patch: Partial<SettingsDialogValues>) => {
    if (patch.theme !== undefined) setPreference(patch.theme);
    if (patch.locale !== undefined) void setLocale(patch.locale);
    if (patch.memoryProfile !== undefined) void setMemoryProfile(patch.memoryProfile);
    if (patch.compileLimit !== undefined) {
      void setMaxCompilePagesOverride(settingsCompileLimitOverride(patch.compileLimit));
    }
    if (patch.autoCheckUpdates !== undefined) setAutoCheckUpdates(patch.autoCheckUpdates);
    if (patch.mcpProvider !== undefined) setMcpProvider(patch.mcpProvider);
  };

  const openDownloadView = () => {
    setSettingsOpen(false);
    setRoute('download');
  };

  const renderAccent = () => {
    const preset = ACCENT_PRESETS.find((p) => p.id === accent);
    return (
      <QSwatchPicker
        ariaLabel={t('settings.accent')}
        testId="settings-accent-group"
        options={ACCENT_PRESETS.map((p) => ({
          id: p.id,
          label: t(p.labelKey),
          color: resolved === 'dark' ? p.darkFill : p.lightFill,
          testId: `settings-accent-${p.id}`,
        }))}
        value={preset?.id ?? null}
        onSelect={(id) => setAccent(id as AccentPresetId)}
        custom={{
          value: customHex,
          seed: resolved === 'dark' ? DEFAULT_ACCENT_PRESET.darkFill : DEFAULT_ACCENT_PRESET.lightFill,
          label: t('settings.accentCustomTip'),
          testId: 'settings-accent-custom',
          onInput: (hex) => setAccent(makeCustomAccent(hex)),
          onPick: (hex) => setAccent(makeCustomAccent(hex)),
        }}
        name={preset ? t(preset.labelKey) : t('settings.accentCustom')}
        hex={customHex}
      />
    );
  };

  const renderCustomTheme = () => (
    <div className={styles.stack}>
      <div className={styles.actionsRow}>
        <QBadge tone={runtime?.customThemeCssPresent ? 'ok' : 'neutral'}>
          {runtime?.customThemeCssPresent ? t('settings.themeActive') : t('settings.themeDefault')}
        </QBadge>
        <input
          key={themeWrite ?? projectGen}
          ref={themeFileInputRef}
          disabled={themeWrite !== null}
          type="file"
          accept=".css,text/css"
          className={styles.hiddenInput}
          data-testid="settings-theme-file-input"
          onChange={(e) => {
            const f = e.target.files?.[0];
            if (f) void setCustomThemeCss(f);
            e.currentTarget.value = '';
          }}
        />
        <QButton
          variant="secondary"
          size="sm"
          icon={<Upload size={12} />}
          busy={themeWrite === 'upload'}
          disabled={themeWrite === 'reset'}
          title={t('settings.themeUploadTip')}
          testId="settings-upload-theme-css"
          onClick={() => themeFileInputRef.current?.click()}
        >
          {t('settings.themeUpload')}
        </QButton>
        <QButton
          variant="ghost"
          size="sm"
          icon={<Download size={12} />}
          title={t('settings.themeTemplateTip')}
          testId="settings-download-theme-template"
          onClick={handleDownloadThemeTemplate}
        >
          {t('settings.themeTemplate')}
        </QButton>
        {runtime?.customThemeCssPresent && (
          <QButton
            variant="ghost"
            size="sm"
            icon={<Trash2 size={12} />}
            busy={themeWrite === 'reset'}
            disabled={themeWrite === 'upload'}
            title={t('settings.themeResetTip')}
            testId="settings-reset-theme-css"
            onClick={() => void setCustomThemeCss(null)}
          >
            {t('settings.themeReset')}
          </QButton>
        )}
      </div>
      <span className={styles.metaText} data-testid="settings-theme-path">
        {runtime?.customThemeCssPresent
          ? t('settings.customThemePresent', {
              path: runtime.customThemeCssPath ?? 'theme.css',
            })
          : t('settings.customThemeHint', {
              path: runtime?.customThemeCssPath ?? '~/.local/share/quire/theme.css',
            })}
      </span>
    </div>
  );

  const mcpSnippetFor = (provider: SettingsMcpProvider) =>
    provider === 'codex'
      ? codexCmd
      : provider === 'antigravity'
        ? antigravityJson
        : provider === 'claude'
          ? claudeCmd
          : mcpJsonSnippet;

  const renderMcpActions = ({ mcpProvider: provider }: SettingsDialogValues) => (
    <div className={styles.actionsRow}>
      <QButton
        variant="ghost"
        size="sm"
        testId="settings-copy-mcp-url"
        icon={copiedKey === 'url' ? <Check size={12} /> : <Copy size={12} />}
        onClick={() => void copyText('url', mcpUrl)}
      >
        {t('settings.copyMcpUrl')}
      </QButton>
      <QButton
        variant="secondary"
        size="sm"
        testId="settings-copy-mcp-snippet"
        icon={copiedKey === provider ? <Check size={12} /> : <Copy size={12} />}
        onClick={() => void copyText(provider, mcpSnippetFor(provider))}
      >
        {provider === 'codex'
          ? t('settings.copyCodexCli')
          : provider === 'claude'
            ? t('settings.copyClaudeCmd')
            : t('settings.copyConfig')}
      </QButton>
    </div>
  );

  const renderMcpSnippet = ({ mcpProvider: provider }: SettingsDialogValues) => (
    <div className={styles.stack}>
      {provider === 'antigravity' && (
        <span className={styles.metaText}>{t('settings.mcpAntigravityHint')}</span>
      )}
      <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
        {mcpSnippetFor(provider)}
      </pre>
      {provider === 'codex' && (
        <>
          <span className={styles.metaText}>{t('settings.mcpCodexTomlHint')}</span>
          <pre className={styles.codeBlock}>{codexToml}</pre>
        </>
      )}
    </div>
  );

  const renderDiagnostics = () => (
    <div className={styles.stack}>
      <div className={styles.diagActionsGrid}>
        <QButton
          variant="secondary"
          size="sm"
          testId="settings-copy-report"
          icon={copiedKey === 'report' ? <Check size={13} /> : <Copy size={13} />}
          onClick={() => void handleCopyReport()}
        >
          {t('settings.copyReport')}
        </QButton>
        <QButton
          variant="secondary"
          size="sm"
          testId="settings-save-report"
          icon={<Download size={13} />}
          onClick={() => void handleSaveReport()}
        >
          {t('settings.saveReport')}
        </QButton>
        <QButton
          variant="secondary"
          size="sm"
          testId="settings-github-issues"
          title={t('settings.reportOnGithubTip')}
          icon={<ExternalLink size={13} />}
          onClick={handleReportOnGithub}
        >
          {t('settings.reportOnGithub')}
        </QButton>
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
              <details open={p.rawIsCause}>
                <summary>{t('settings.diagnosticsEngineText')}</summary>
                <pre className={styles.codeBlock}>{p.raw}</pre>
              </details>
            </div>
          ))}
          <div className={styles.actionsRow}>
            <QButton
              variant="ghost"
              size="sm"
              icon={<Trash2 size={13} />}
              testId="settings-clear-problems"
              onClick={clearProblemLog}
            >
              {t('settings.clearProblems')}
            </QButton>
            <QButton
              variant="ghost"
              size="sm"
              icon={<Trash2 size={13} />}
              disabled={clearingTraces}
              title={t('settings.clearTracesTip')}
              testId="settings-clear-traces"
              onClick={() => void handleClearTraces()}
            >
              {t('settings.clearTraces')}
            </QButton>
          </div>
        </div>
      )}
      {problemLog.length === 0 && (
        <div className={styles.actionsRow}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<Trash2 size={13} />}
            disabled={clearingTraces}
            title={t('settings.clearTracesTip')}
            testId="settings-clear-traces"
            onClick={() => void handleClearTraces()}
          >
            {t('settings.clearTraces')}
          </QButton>
        </div>
      )}
    </div>
  );

  const renderRuntime = () => (
    <div className={styles.actionsRow}>
      <QBadge tone="accent">
        {isNative ? t('settings.runtimeNative') : t('settings.runtimeBrowser')}
      </QBadge>
      {!isNative && (
        <QButton
          variant="secondary"
          size="sm"
          icon={<Download size={13} />}
          onClick={openDownloadView}
        >
          {t('file.downloadNative')}
        </QButton>
      )}
    </div>
  );

  const effectiveUpdateState =
    updateState.kind !== 'idle'
      ? updateState
      : latestRelease && compareCalVer(currentVersion, latestRelease.version) < 0
        ? ({ kind: 'available', manifest: latestRelease } as const)
        : updateState;

  const renderUpdateResult = () => {
    if (effectiveUpdateState.kind === 'up_to_date') {
      return (
        <div className={studioStyles.diagRow} data-testid="settings-update-result">
          <span>{t('settings.upToDateShort')}</span>
          <QBadge tone="ok">{effectiveUpdateState.latest}</QBadge>
        </div>
      );
    }
    if (effectiveUpdateState.kind === 'available') {
      return (
        <div
          className={`${studioStyles.banner} ${studioStyles.bannerAccent}`}
          data-testid="settings-update-result"
        >
          <span>
            {isNative
              ? t('settings.updateAvailable', {
                  latest: effectiveUpdateState.manifest.version,
                  current: currentVersion,
                })
              : t('settings.desktopReleaseAvailable', {
                  latest: effectiveUpdateState.manifest.version,
                })}
          </span>
          <QButton variant="primary" size="sm" onClick={openDownloadView}>
            {t('common.download')}
          </QButton>
        </div>
      );
    }
    if (effectiveUpdateState.kind === 'error') {
      return (
        <div className={studioStyles.diagRow} data-testid="settings-update-result">
          <span className={styles.errorText}>{t('settings.updateOffline')}</span>
        </div>
      );
    }
    return null;
  };

  const renderVersion = () => (
    <div className={styles.stack}>
      <div className={styles.actionsRow}>
        <span className={styles.metaText}>
          {t('settings.currentVersion', { version: currentVersion })} ·{' '}
          {t(isNative && autoCheckUpdates ? 'settings.dailyChecks' : 'settings.noPhoneHome')}
        </span>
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
      {renderUpdateResult()}
    </div>
  );

  const sections = buildSettingsDialogSections({
    t,
    locales,
    isNative,
    customThemeCssPresent: Boolean(runtime?.customThemeCssPresent),
    renderAccent,
    openFormatGuide: () => setFormatGuideOpen(true),
    renderRuntime,
    renderCustomTheme,
    renderMcpActions,
    renderMcpSnippet,
    renderDiagnostics,
    renderVersion,
  });

  return (
    <QOptionsDialog<SettingsDialogValues>
      open={settingsOpen}
      onOpenChange={setSettingsOpen}
      title={t('settings.title')}
      size="md"
      fixedSize="compact"
      testId="settings-dialog"
      sections={sections}
      values={values}
      onChange={handleChange}
      revealSelector={settingsFocus ? SETTINGS_FOCUS_SELECTORS[settingsFocus] : null}
      footer={{ closeLabel: t('common.close'), closeTestId: 'settings-close' }}
    />
  );
}
