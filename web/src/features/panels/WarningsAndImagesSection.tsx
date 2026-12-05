import { Image as ImageIcon } from '@/ui/icons';
import { canWriteHostLibrary, type ImageDiagnostic } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { findNodeSummary } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';
import {
  dpiSeverityLabel,
  imageRoleLabel,
  imageWarningHint,
  type InspectorWarning,
  warningActionsFor,
} from './inspectorWarnings';

/**
 * Craft Inspector "Images" tab: the gallery shortcut and every low-resolution image, each opening
 * the dialog or tab that owns its artwork.
 */
export function ImageWarningsSection({
  imageWarnings,
  onTuneChapter,
}: {
  imageWarnings: ImageDiagnostic[];
  /** Opens the chapter whose override sets a drop-cap initial in the Overrides tab. */
  onTuneChapter: (nodeId: number) => void;
}) {
  const { t } = useI18n();
  const { structure, setImagesModalOpen, setPageDesignTarget, setAssetsOpen } = useStudioShallow(
    (s) => ({
      structure: s.structure,
      setImagesModalOpen: s.setImagesModalOpen,
      setPageDesignTarget: s.setPageDesignTarget,
      setAssetsOpen: s.setAssetsOpen,
    }),
  );

  const openImageWarning = (img: ImageDiagnostic) => {
    switch (img.role) {
      case 'title_page':
      case 'end_page':
        setPageDesignTarget({ kind: img.role });
        return;
      case 'divider_page':
        if (img.node_id != null) {
          setPageDesignTarget({
            kind: 'divider_page',
            nodeId: img.node_id,
            title: findNodeSummary(structure?.tree ?? [], img.node_id)?.title ?? '',
          });
        }
        return;
      case 'scene_break':
        setAssetsOpen(true);
        return;
      case 'drop_cap':
        if (img.node_id != null) {
          onTuneChapter(img.node_id);
        } else {
          setAssetsOpen(true);
        }
        return;
      default:
        setImagesModalOpen(true, img.asset_id);
    }
  };

  return (
    <>
      <div className={styles.ribbonRow}>
        <QButton
          variant="secondary"
          size="xs"
          icon={<ImageIcon size={13} />}
          onClick={() => setImagesModalOpen(true)}
        >
          {t('images.openGallery')}
        </QButton>
      </div>
      {imageWarnings.length === 0 ? (
        <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
          {t('inspector.noImageWarnings')}
        </div>
      ) : (
        imageWarnings.map((img) => {
          const roleLabel = imageRoleLabel(img.role, t);
          const hint = imageWarningHint(img, t);
          const severityLabel = dpiSeverityLabel(img.severity, t);
          const badgeText =
            img.effective_dpi != null
              ? `${t('images.dpiValue', { dpi: Math.floor(img.effective_dpi) })} · ${severityLabel}`
              : severityLabel;
          return (
            <div
              key={`${img.role}:${img.node_id ?? ''}:${img.asset_id}`}
              className={styles.diagRow}
            >
              <span>
                <QBadge tone={img.severity === 'critical' ? 'danger' : 'warn'}>
                  {badgeText}
                </QBadge>{' '}
                {roleLabel && <QBadge tone="neutral">{roleLabel}</QBadge>}{' '}
                <strong>{img.asset_id}</strong>{' '}
                {hint ? `· ${hint}` : ''}
              </span>
              <QButton variant="ghost" size="xs" onClick={() => openImageWarning(img)}>
                {t('common.open')}
              </QButton>
            </div>
          );
        })
      )}
    </>
  );
}

/**
 * Craft Inspector "Warnings" tab: engine and layout warnings, each with the actions that lead to
 * its fix.
 */
export function WarningsSection({
  warnings,
  imageWarningCount,
  canTypeset,
}: {
  warnings: InspectorWarning[];
  /** Image warnings live on their own tab; an empty list here points to them. */
  imageWarningCount: number;
  canTypeset: boolean;
}) {
  const i18n = useI18n();
  const { t, tp } = i18n;
  const {
    runtime,
    selectedNodeId,
    creepAuto,
    setInspectorTab,
    setRibbonTab,
    setAssetsOpen,
    setImposeOptionsOpen,
    pulseSpotlight,
    openAutoSplit,
    toggleNodeExcluded,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    selectedNodeId: s.selectedNodeId,
    creepAuto: s.volumeSettings?.imposition.creep_mode === 'auto',
    setInspectorTab: s.setInspectorTab,
    setRibbonTab: s.setRibbonTab,
    setAssetsOpen: s.setAssetsOpen,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    pulseSpotlight: s.pulseSpotlight,
    openAutoSplit: s.openAutoSplit,
    toggleNodeExcluded: s.toggleNodeExcluded,
  }));
  const canWriteLibrary = canWriteHostLibrary(runtime);

  return (
    <>
      {warnings.length === 0 ? (
        imageWarningCount > 0 && canTypeset ? (
          <div className={styles.diagRow}>
            <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
              {tp('inspector.noLayoutWarningsWithImages', imageWarningCount)}
            </span>
            <QButton
              variant="secondary"
              size="xs"
              testId="inspector-goto-images"
              onClick={() => setInspectorTab('images')}
            >
              {t('inspector.gotoImages')}
            </QButton>
          </div>
        ) : (
          <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
            {t('inspector.noWarnings')}
          </div>
        )
      ) : (
        warnings.map((warn, idx) => {
          const parsed = warningActionsFor(warn, i18n, {
            creepAuto,
            canWriteHostLibrary: canWriteLibrary,
          });
          const isOversizeWarn = warn.uiKind === 'oversize';
          const isExcludedWarn = warn.uiKind === 'excluded' && selectedNodeId !== null;
          const visibleActions = canTypeset
            ? parsed.actions
            : parsed.actions.filter(
                (act) => act.tab !== 'typeset' && act.tab !== 'edit' && act.tab !== 'structure',
              );
          return (
            <div key={idx} className={styles.diagRow}>
              <span>{parsed.text}</span>
              {(visibleActions.length > 0 || isOversizeWarn || isExcludedWarn) && (
                <div className={styles.ribbonRow}>
                  {isOversizeWarn && (
                    <QButton
                      variant="secondary"
                      size="xs"
                      onClick={() => openAutoSplit()}
                    >
                      {t('structure.autoSplit')}
                    </QButton>
                  )}
                  {isExcludedWarn && selectedNodeId !== null && (
                    <QButton
                      variant="secondary"
                      size="xs"
                      onClick={() => void toggleNodeExcluded(selectedNodeId)}
                    >
                      {t('canvas.reincludeChapter')}
                    </QButton>
                  )}
                  {visibleActions.map((act) => (
                    <QButton
                      key={act.label}
                      variant="secondary"
                      size="xs"
                      onClick={() => {
                        setRibbonTab(act.tab);
                        if (act.openAssets) {
                          setAssetsOpen(true);
                          window.setTimeout(
                            () => pulseSpotlight(act.selector, act.beaconLabel),
                            120,
                          );
                        } else if (act.openImposeOptions) {
                          setImposeOptionsOpen(true);
                          window.setTimeout(
                            () => pulseSpotlight(act.selector, act.beaconLabel),
                            120,
                          );
                        } else {
                          window.setTimeout(
                            () => pulseSpotlight(act.selector, act.beaconLabel),
                            60,
                          );
                        }
                      }}
                    >
                      {act.label}
                    </QButton>
                  ))}
                </div>
              )}
            </div>
          );
        })
      )}
    </>
  );
}
