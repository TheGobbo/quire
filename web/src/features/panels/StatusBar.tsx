import { ChevronDown, ChevronUp, TriangleAlert } from '@/ui/icons';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useOversizeInfo } from '@/features/canvas/OversizeGuidance';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';

export function StatusBar() {
  const { t, tp, formatNumber } = useI18n();
  const {
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    images,
    compileState,
    inspectorOpen,
    setInspectorOpen,
    setInspectorTab,
    busyLabel,
    dismissedOversize,
    setDismissedOversize,
  } = useStudio();
  const oversize = useOversizeInfo();

  const activeEstimate = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const pages = diagnostics?.total_pages ?? activeEstimate?.estimated_pages ?? null;
  const sigs = diagnostics?.signature_plan ?? activeEstimate?.estimated_signature_plan ?? null;
  const spineMm = diagnostics?.estimated_spine_mm ?? activeEstimate?.estimated_spine_mm ?? null;
  const shortEnds = diagnostics?.short_trailing_pages.length ?? 0;
  const widows = diagnostics?.widows_and_orphans.length ?? 0;
  const imageWarnCount =
    diagnostics?.image_warnings.length ??
    images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;
  const uniqueEngineWarnings = Array.from(
    new Set([
      ...(structure?.import_warnings ?? []),
      ...(structure?.warnings ?? []),
      ...(volumeSettings?.warnings ?? []),
      ...(diagnostics?.warnings ?? []),
      ...(imposedOutput?.warnings ?? []),
    ]),
  );
  const engineWarnCount = uniqueEngineWarnings.length;
  const warningCount = engineWarnCount + imageWarnCount;

  const stateLabel =
    compileState === 'compiling'
      ? t('status.compiling')
      : compileState === 'imposing'
        ? t('status.imposing')
        : compileState === 'error'
          ? t('status.error')
          : !structure
            ? t('status.noProject')
            : diagnostics
              ? t('status.compiled')
              : t('status.preview');

  const stateTone =
    compileState === 'error'
      ? 'danger'
      : compileState === 'compiling' || compileState === 'imposing'
        ? 'warn'
        : diagnostics
          ? 'ok'
          : 'neutral';

  return (
    <footer className={styles.statusBar} role="status" aria-live="polite">
      <div className={styles.statusMetrics} data-testid="status-telemetry">
        {busyLabel ? (
          <span className={styles.statusBusy} data-testid="status-busy">
            <span className={styles.spinner} aria-hidden="true" />
            {busyLabel}
          </span>
        ) : (
          <QBadge tone={stateTone} testId="status-compile-badge">
            {stateLabel}
          </QBadge>
        )}

        {structure && (
          <>
            <span>
              {t('status.volumeOf', { id: activeVolumeId, total: structure.volumes.length })}
            </span>
            {pages !== null && (
              <>
                <span className={styles.statusSep}>·</span>
                <span>{t('status.pages', { pages: formatNumber(pages, 0) })}</span>
              </>
            )}
            {sigs && (
              <>
                <span className={styles.statusSep}>·</span>
                <span>
                  {tp('status.sigs', sigs.sheets_per_sig.length, {
                    blanks: sigs.blank_pages,
                  })}
                </span>
              </>
            )}
            {spineMm !== null && (
              <>
                <span className={styles.statusSep}>·</span>
                <span>{t('status.spine', { mm: formatNumber(spineMm, 1) })}</span>
              </>
            )}
            {diagnostics && (
              <>
                <span className={styles.statusSep}>·</span>
                {shortEnds === 0 && widows === 0 ? (
                  <span data-testid="status-layout-clean">{t('status.layoutClean')}</span>
                ) : (
                  <>
                    {shortEnds > 0 && (
                      <button
                        type="button"
                        className={styles.statusLink}
                        style={{ color: 'var(--q-warn)' }}
                        onClick={() => {
                          setInspectorTab('trailing');
                          setInspectorOpen(true);
                        }}
                      >
                        {tp('status.shortEnds', shortEnds)}
                      </button>
                    )}
                    {shortEnds > 0 && widows > 0 && <span className={styles.statusSep}>·</span>}
                    {widows > 0 && (
                      <button
                        type="button"
                        className={styles.statusLink}
                        style={{ color: 'var(--q-warn)' }}
                        onClick={() => {
                          setInspectorTab('widows');
                          setInspectorOpen(true);
                        }}
                      >
                        {tp('status.widows', widows)}
                      </button>
                    )}
                  </>
                )}
              </>
            )}
          </>
        )}
      </div>

      <div className={styles.ribbonRow}>
        {oversize && dismissedOversize === oversize.key && (
          <button
            type="button"
            className={styles.statusWarnings}
            data-testid="status-oversize"
            onClick={() => setDismissedOversize(null)}
          >
            <TriangleAlert size={14} aria-hidden="true" />
            {t('oversize.reopen')}
          </button>
        )}
        {warningCount > 0 && (
          <button
            type="button"
            className={styles.statusWarnings}
            data-testid="status-warnings"
            onClick={() => {
              setInspectorTab(engineWarnCount > 0 ? 'warnings' : 'images');
              setInspectorOpen(true);
            }}
          >
            <TriangleAlert size={14} aria-hidden="true" />
            {tp('status.warnings', warningCount)}
          </button>
        )}
        {structure && (
          <QButton
            variant="ghost"
            size="xs"
            title={t('tip.inspector')}
            testId="status-inspector-toggle"
            icon={inspectorOpen ? <ChevronDown size={13} /> : <ChevronUp size={13} />}
            onClick={() => setInspectorOpen(!inspectorOpen)}
          >
            {t('status.inspectorToggle')}
          </QButton>
        )}
      </div>
    </footer>
  );
}
