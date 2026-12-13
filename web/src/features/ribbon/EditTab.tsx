import { useMemo } from 'react';
import { BookPages, FindReplace, Image as ImageIcon, SmartTypography } from '@/ui/icons';
import styles from '@/components/studio.module.css';
import { resolveDefaultBookPagesTarget } from '@/features/bookPages/bookPagesModel';
import { filterImagesForVolume } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QBadgedIcon, QButton, QToolbar, QToolbarGroup } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

export function EditTab() {
  const { locale, t, tp } = useI18n();
  const storeApi = useStudioStoreApi();
  const cmdLabel = (label: string, explicitAriaLabel?: string) =>
    ribbonCmdProps(label, locale, styles.ribbonBtnWide, explicitAriaLabel);
  const {
    hasProject,
    volumes,
    activeVolumeId,
    images,
    canTypeset,
    editFindBarOpen,
    rightToolPanel,
    setRightToolPanel,
    openQuickFind,
    closeQuickFind,
    closeEditReview,
    setImagesModalOpen,
    setPageDesignTarget,
  } = useStudioShallow((s) => ({
    hasProject: s.structure !== null,
    volumes: s.structure?.volumes,
    activeVolumeId: s.activeVolumeId,
    images: s.images,
    canTypeset: s.capabilities.can_typeset,
    editFindBarOpen: s.editFindBarOpen,
    rightToolPanel: s.rightToolPanel,
    setRightToolPanel: s.setRightToolPanel,
    openQuickFind: s.openQuickFind,
    closeQuickFind: s.closeQuickFind,
    closeEditReview: s.closeEditReview,
    setImagesModalOpen: s.setImagesModalOpen,
    setPageDesignTarget: s.setPageDesignTarget,
  }));

  const activeNodeIds = useMemo(() => {
    const activeVol = volumes?.find((v) => v.volume_id === activeVolumeId);
    return activeVol?.node_ids && activeVol.node_ids.length > 0 ? new Set(activeVol.node_ids) : null;
  }, [volumes, activeVolumeId]);
  const lowDpiCount = useMemo(() => {
    const scopedImages = filterImagesForVolume(images, activeNodeIds);
    return scopedImages.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;
  }, [images, activeNodeIds]);
  const lowDpiText = lowDpiCount > 0 ? tp('images.lowDpiCount', lowDpiCount) : '';
  const findActive = editFindBarOpen || rightToolPanel === 'find';

  const openBookPages = () => {
    const s = storeApi.getState();
    setPageDesignTarget(
      resolveDefaultBookPagesTarget({
        canvasView: s.canvasView,
        activeSpreadPage: s.activeSpreadPage,
        diagnostics: s.diagnostics,
        selectedNodeId: s.selectedNodeId,
        tree: s.structure?.tree,
      }),
    );
  };

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.edit')}
      testId="ribbon-panel-edit"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <QToolbarGroup label={t('edit.group.tools')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<FindReplace />}
          title={t('tip.findReplace')}
          active={findActive}
          pressed={findActive}
          disabled={!hasProject}
          testId="ribbon-find-replace"
          onClick={() => {
            if (findActive) {
              closeQuickFind();
              closeEditReview('close');
            } else {
              openQuickFind();
            }
          }}
          {...cmdLabel(t('edit.findReplace'))}
        />
        <QButton
          variant="ribbon"
          icon={<SmartTypography />}
          title={t('tip.smartTypography')}
          active={rightToolPanel === 'smart'}
          pressed={rightToolPanel === 'smart'}
          disabled={!hasProject}
          testId="ribbon-smart-typography"
          onClick={() => {
            if (rightToolPanel === 'smart') {
              closeEditReview('close');
            } else {
              setRightToolPanel('smart');
            }
          }}
          {...cmdLabel(t('edit.smartTypography'))}
        />
        <QButton
          variant="ribbon"
          icon={
            <QBadgedIcon
              icon={<ImageIcon />}
              count={lowDpiCount}
              testId="images-low-dpi-badge"
            />
          }
          title={
            lowDpiCount > 0
              ? t('tip.illustrationsLowDpi', { lowDpi: lowDpiText })
              : t('tip.illustrations')
          }
          disabled={!hasProject}
          testId="ribbon-open-images"
          onClick={() => setImagesModalOpen(true)}
          {...cmdLabel(
            t('edit.openIllustrations'),
            lowDpiCount > 0 ? `${t('edit.openIllustrations')} (${lowDpiText})` : undefined,
          )}
        />
        <QButton
          variant="ribbon"
          icon={<BookPages />}
          title={t('tip.bookPages')}
          disabled={!hasProject || !canTypeset}
          testId="ribbon-book-pages"
          onClick={openBookPages}
          {...cmdLabel(t('pageDesign.dialogTitle'))}
        />
      </QToolbarGroup>
    </QToolbar>
  );
}
