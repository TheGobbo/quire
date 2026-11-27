import { Check, Copy, Download, ExternalLink, RefreshCw, Trash2 } from '@/ui/icons';
import { useEffect, useState } from 'react';
import { buildDiagnosticReport } from '@/client/diagnosticReport';
import type { MemoryProfile } from '@/client/types';
import {
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  githubIssuesUrl,
  type ReleaseManifest,
} from '@/client/version';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { type ThemePreference, useTheme } from '@/theme/ThemeProvider';
import { QBadge, QButton, QDialog, QSegmentedControl, QSelect, QSeparator, scrollElementIntoContainer } from '@/ui';

export function SettingsDialog() {
  const { t, tp, formatDate, locale, locales, setLocale } = useI18n();
  const { preference, setPreference } = useTheme();
  const {
    runtime,
    structure,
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
  } = useStudio();

  const issuesUrl = githubIssuesUrl();

  const [checking, setChecking] = useState(false);
  const [updateState, setUpdateState] = useState<
    | { kind: 'idle' }
    | { kind: 'up_to_date'; latest: string }
    | { kind: 'available'; manifest: ReleaseManifest }
    | { kind: 'error'; message: string }
  >({ kind: 'idle' });
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const isNative = runtime?.mode === 'local_native';
  const currentVersion = runtime?.version ?? '2026.11.25';
  const mcpUrl = runtime?.localMcpUrl ?? 'http://127.0.0.1:7420/mcp';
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

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      pushToast('ok', t('common.copied'));
      window.setTimeout(() => setCopiedKey(null), 1800);
    } catch {
      pushToast('warn', 'Clipboard unavailable');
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

  const importWarningCount =
    (structure?.import_warnings?.length ?? 0) + (structure?.warnings?.length ?? 0);

  const makeReport = async () =>
    buildDiagnosticReport({
      runtime,
      structure,
      problems: problemLog,
      traces: (await getTraces(false)) ?? '(engine traces unavailable: the engine did not answer)',
      now: new Date(),
      userAgent: navigator.userAgent,
    });

  const handleCopyReport = async () => {
    const report = await makeReport();
    try {
      await navigator.clipboard.writeText(report);
      setCopiedKey('report');
      pushToast('ok', t('settings.reportCopied'));
      window.setTimeout(() => setCopiedKey(null), 1800);
    } catch {
      pushToast('warn', 'Clipboard unavailable');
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

  const handleCheckUpdates = async () => {
    setChecking(true);
    try {
      const url = isNative ? DEFAULT_RELEASE_MANIFEST_URL : '/release.json';
      const manifest = await fetchReleaseManifest(url);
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
      <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
        {/* Runtime Mode */}
        <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className={styles.blockCardHeader}>
            <strong>{t('settings.runtime')}</strong>
            <QBadge tone={isNative ? 'ok' : 'accent'}>
              {isNative ? t('settings.runtimeNative') : t('settings.runtimeBrowser')}
            </QBadge>
          </div>
          {!isNative && (
            <div className={`${styles.banner} ${styles.bannerWarn}`}>
              <span style={{ fontSize: 'var(--q-text-xs)' }}>{t('settings.browserDisclaimer')}</span>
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
        <section className={styles.formGrid}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.appearance')}</strong>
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

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.language')}</strong>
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
        <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.memoryTitle')}</strong>
          <div>
            <QSegmentedControl<MemoryProfile>
              value={memoryProfile}
              ariaLabel={t('settings.memoryTitle')}
              testId="settings-memory-profile"
              options={[
                { value: 'low_memory', label: t('settings.memoryLow') },
                { value: 'balanced', label: t('settings.memoryBalanced') },
                { value: 'fast', label: t('settings.memoryFast') },
              ]}
              onChange={setMemoryProfile}
            />
          </div>
          <span
            style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}
            data-testid="settings-memory-hint"
          >
            {memoryProfile === 'low_memory'
              ? t('settings.memoryLowHint')
              : memoryProfile === 'fast'
                ? t('settings.memoryFastHint')
                : t('settings.memoryBalancedHint')}
          </span>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBlockStart: 8 }}>
            <QSelect<string>
              label={t('settings.compileLimitTitle')}
              ariaLabel={t('settings.compileLimitTitle')}
              value={maxCompilePagesOverride === null ? 'default' : String(maxCompilePagesOverride)}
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
            {maxCompilePagesOverride !== null && (
              <div
                className={`${styles.banner} ${styles.bannerWarn}`}
                data-testid="settings-compile-limit-warning"
              >
                <span style={{ fontSize: 'var(--q-text-xs)' }}>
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
            <section style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.customTheme')}</strong>
              <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
                {runtime.customThemeCssPresent
                  ? t('settings.customThemePresent', {
                      path: runtime.customThemeCssPath ?? 'theme.css',
                    })
                  : t('settings.customThemeHint', {
                      path: runtime.customThemeCssPath ?? '~/.local/share/quire/theme.css',
                    })}
              </span>
            </section>
          </>
        )}

        {/* Local MCP Server */}
        {isNative && (
          <>
            <QSeparator />
            <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              <div className={styles.blockCardHeader}>
                <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.mcpTitle')}</strong>
                <div className={styles.ribbonRow}>
                  <QButton
                    variant="primary"
                    size="xs"
                    testId="settings-copy-mcp-url"
                    icon={copiedKey === 'url' ? <Check size={12} /> : <Copy size={12} />}
                    onClick={() => void copyText('url', mcpUrl)}
                  >
                    {t('settings.copyMcpUrl')}
                  </QButton>
                  <QButton
                    variant="secondary"
                    size="xs"
                    testId="settings-copy-claude-cmd"
                    icon={copiedKey === 'claude' ? <Check size={12} /> : <Copy size={12} />}
                    onClick={() => void copyText('claude', claudeCmd)}
                  >
                    {t('settings.copyClaudeCmd')}
                  </QButton>
                </div>
              </div>
              <pre className={styles.codeBlock} data-testid="settings-mcp-url-block">
                {mcpUrl}
                {'\n'}
                {claudeCmd}
              </pre>
              <pre className={styles.codeBlock}>{mcpJsonSnippet}</pre>
            </section>
          </>
        )}

        <QSeparator />

        {/* Diagnostics: copyable report for failed imports / compiles */}
        <section
          style={{ display: 'flex', flexDirection: 'column', gap: 6 }}
          data-testid="settings-diagnostics"
        >
          <div className={styles.blockCardHeader}>
            <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.diagnostics')}</strong>
            <div style={{ display: 'flex', gap: 6, flexShrink: 0 }}>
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
              {issuesUrl && (
                <a
                  href={issuesUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  style={{ textDecoration: 'none' }}
                >
                  <QButton
                    variant="secondary"
                    size="xs"
                    testId="settings-github-issues"
                    icon={<ExternalLink size={13} />}
                  >
                    {t('settings.reportOnGithub')}
                  </QButton>
                </a>
              )}
            </div>
          </div>
          <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
            {t('settings.diagnosticsHint')}
          </div>

          <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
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
                    <pre className={styles.codeBlock} style={{ whiteSpace: 'pre-wrap' }}>
                      {p.raw}
                    </pre>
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
        <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className={styles.blockCardHeader}>
            <div>
              <strong style={{ fontSize: 'var(--q-text-sm)' }}>{t('settings.versionTitle')}</strong>
              <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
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
            <div className={styles.diagRow} data-testid="settings-update-result">
              <span>{t('settings.upToDateShort')}</span>
              <QBadge tone="ok">{updateState.latest}</QBadge>
            </div>
          )}

          {updateState.kind === 'available' && (
            <div className={`${styles.banner} ${styles.bannerWarn}`} data-testid="settings-update-result">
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
            <div className={styles.diagRow} data-testid="settings-update-result">
              <span style={{ color: 'var(--q-danger)' }}>
                {t('settings.updateError', { error: updateState.message })}
              </span>
            </div>
          )}
        </section>
      </div>
    </QDialog>
  );
}
