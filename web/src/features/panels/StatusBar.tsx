import { ChevronDown, ChevronUp, TriangleAlert } from '@/ui/icons';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';

export function StatusBar() {
  const { t, tp, formatNumber } = useI18n();
  const {
    runtime,
    structure,
    activeVolumeId,
    diagnostics,
    compileState,
    inspectorOpen,
    setInspectorOpen,
    setInspectorTab,
  } = useStudio();

  const activeEstimate = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const pages = diagnostics?.total_pages ?? activeEstimate?.estimated_pages ?? null;
  const sigs = diagnostics?.signature_plan ?? activeEstimate?.estimated_signature_plan ?? null;
  const spineMm = diagnostics?.estimated_spine_mm ?? activeEstimate?.estimated_spine_mm ?? null;
  const shortEnds = diagnostics?.short_trailing_pages.length ?? 0;
  const widows = diagnostics?.widows_and_orphans.length ?? 0;
  const warningCount =
    (diagnostics?.warnings.length ?? 0) +
    (diagnostics?.image_warnings.length ?? 0) +
    (structure?.warnings?.length ?? 0) +
    (structure?.import_warnings?.length ?? 0);

  const stateLabel =
    compileState === 'compiling'
      ? t('status.compiling')
      : compileState === 'imposing'
        ? t('status.imposing')
        : compileState === 'error'
          ? t('status.error')
          : structure
            ? t('status.ready')
            : t('status.noProject');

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
        <QBadge tone={stateTone} testId="status-compile-badge">
          {stateLabel}
        </QBadge>

        {runtime && (
          <span>
            {runtime.mode === 'local_native' ? 'Native' : 'WASM'} · v{runtime.version}
          </span>
        )}

        {structure && (
          <>
            <span>·</span>
            <span>{t('pane.volBadge', { id: activeVolumeId })}</span>
            {pages !== null && (
              <>
                <span>·</span>
                <span>{t('status.pages', { pages: formatNumber(pages, 0) })}</span>
              </>
            )}
            {sigs && (
              <>
                <span>·</span>
                <span>
                  {t('status.sigs', {
                    sigs: sigs.sheets_per_sig.length,
                    blanks: sigs.blank_pages,
                  })}
                </span>
              </>
            )}
            {spineMm !== null && (
              <>
                <span>·</span>
                <span>{t('status.spine', { mm: formatNumber(spineMm, 1) })}</span>
              </>
            )}
            {diagnostics && (
              <>
                <span>·</span>
                <button
                  type="button"
                  style={{
                    background: 'none',
                    border: 'none',
                    padding: 0,
                    color: shortEnds > 0 ? 'var(--q-warn)' : 'inherit',
                    cursor: 'pointer',
                    font: 'inherit',
                  }}
                  onClick={() => {
                    setInspectorTab('trailing');
                    setInspectorOpen(true);
                  }}
                >
                  {tp('status.shortEnds', shortEnds)}
                </button>
                <span>·</span>
                <button
                  type="button"
                  style={{
                    background: 'none',
                    border: 'none',
                    padding: 0,
                    color: widows > 0 ? 'var(--q-warn)' : 'inherit',
                    cursor: 'pointer',
                    font: 'inherit',
                  }}
                  onClick={() => {
                    setInspectorTab('widows');
                    setInspectorOpen(true);
                  }}
                >
                  {tp('status.widows', widows)}
                </button>
              </>
            )}
          </>
        )}
      </div>

      <div className={styles.ribbonRow}>
        {warningCount > 0 && (
          <QBadge tone="warn">
            <TriangleAlert size={11} aria-hidden="true" />
            {warningCount}
          </QBadge>
        )}
        <QButton
          variant="ghost"
          size="xs"
          testId="status-inspector-toggle"
          icon={inspectorOpen ? <ChevronDown size={13} /> : <ChevronUp size={13} />}
          onClick={() => setInspectorOpen(!inspectorOpen)}
        >
          {t('status.inspectorToggle')}
        </QButton>
      </div>
    </footer>
  );
}
