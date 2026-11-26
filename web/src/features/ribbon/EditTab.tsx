import { Image as ImageIcon, Replace, Sparkles } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';

export function EditTab() {
  const { t } = useI18n();
  const { structure, images, rightToolPanel, setRightToolPanel, setImagesModalOpen } = useStudio();

  const hasProject = Boolean(structure);
  const lowDpiCount = images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;

  return (
    <QToolbar ariaLabel={t('ribbon.tab.edit')} testId="ribbon-panel-edit">
      <QToolbarGroup label={t('edit.group.tools')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Replace size={17} />}
          title={t('tip.findReplace')}
          active={rightToolPanel === 'find'}
          disabled={!hasProject}
          testId="ribbon-find-replace"
          onClick={() => setRightToolPanel(rightToolPanel === 'find' ? null : 'find')}
        >
          {t('edit.findReplace')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Sparkles size={17} />}
          title={t('tip.smartTypography')}
          active={rightToolPanel === 'smart'}
          disabled={!hasProject}
          testId="ribbon-smart-typography"
          onClick={() => setRightToolPanel(rightToolPanel === 'smart' ? null : 'smart')}
        >
          {t('edit.smartTypography')}
        </QButton>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('images.openGallery')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<ImageIcon size={17} />}
          title={t('tip.illustrations')}
          disabled={!hasProject}
          testId="ribbon-open-images"
          onClick={() => setImagesModalOpen(true)}
        >
          {t('edit.openIllustrations')}
        </QButton>
        {lowDpiCount > 0 && (
          <QBadge tone="warn" testId="images-low-dpi-badge">
            {lowDpiCount} {t('images.dpiLow')}
          </QBadge>
        )}
      </QToolbarGroup>
    </QToolbar>
  );
}
