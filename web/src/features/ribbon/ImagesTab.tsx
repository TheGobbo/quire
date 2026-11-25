import { Image as ImageIcon, RefreshCw } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function ImagesTab() {
  const { t, tp } = useI18n();
  const { structure, images, setImagesModalOpen, refreshImages } = useStudio();
  const hasProject = Boolean(structure);
  const lowCount = images.filter((i) => i.severity !== 'ok').length;

  return (
    <QToolbar ariaLabel={t('ribbon.tab.images')} testId="ribbon-panel-images">
      <QToolbarGroup label={t('images.group.overview')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<ImageIcon size={17} />}
          disabled={!hasProject}
          testId="ribbon-open-images"
          onClick={() => setImagesModalOpen(true)}
        >
          {t('images.openGallery')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<RefreshCw size={17} />}
          disabled={!hasProject}
          ariaLabel="Refresh Image List"
          onClick={refreshImages}
        >
          {t('common.refresh')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('images.group.prep')}>
        <QBadge tone="neutral" testId="images-total-badge">
          {tp('images.countSummary', images.length)}
        </QBadge>
        {lowCount > 0 && (
          <QBadge tone="warn" testId="images-low-dpi-badge">
            {lowCount} {t('images.dpiLow')}
          </QBadge>
        )}
      </QToolbarGroup>
    </QToolbar>
  );
}
