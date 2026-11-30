import { Image as ImageIcon, Replace, Sparkles } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadgedIcon, QButton, QToolbar, QToolbarGroup } from '@/ui';

export function EditTab() {
  const { t, tp } = useI18n();
  const { structure, images, rightToolPanel, setRightToolPanel, setImagesModalOpen } = useStudio();

  const hasProject = Boolean(structure);
  const lowDpiCount = images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;
  const lowDpiText = lowDpiCount > 0 ? tp('images.lowDpiCount', lowDpiCount) : '';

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
          icon={<Replace size={17} />}
          title={t('tip.findReplace')}
          active={rightToolPanel === 'find'}
          pressed={rightToolPanel === 'find'}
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
          pressed={rightToolPanel === 'smart'}
          disabled={!hasProject}
          testId="ribbon-smart-typography"
          onClick={() => setRightToolPanel(rightToolPanel === 'smart' ? null : 'smart')}
        >
          {t('edit.smartTypography')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={
            <QBadgedIcon
              icon={<ImageIcon size={17} />}
              count={lowDpiCount}
              testId="images-low-dpi-badge"
            />
          }
          title={
            lowDpiCount > 0
              ? t('tip.illustrationsLowDpi', { lowDpi: lowDpiText })
              : t('tip.illustrations')
          }
          ariaLabel={
            lowDpiCount > 0 ? `${t('edit.openIllustrations')} (${lowDpiText})` : undefined
          }
          disabled={!hasProject}
          testId="ribbon-open-images"
          onClick={() => setImagesModalOpen(true)}
        >
          {t('edit.openIllustrations')}
        </QButton>
      </QToolbarGroup>
    </QToolbar>
  );
}
