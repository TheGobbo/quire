import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { MEMORY_PROFILE_VIEW } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

/** PDF.js can finish a page successfully while dropping images over maxImageSize. */
export function PdfPreviewNotice() {
  const { t } = useI18n();
  const limit = useStudioSelector((s) => {
    const { maxPdfPixels } = MEMORY_PROFILE_VIEW[s.memoryProfile];
    return (s.diagnostics?.max_raster_pixels ?? 0) > maxPdfPixels ? maxPdfPixels : null;
  });
  if (limit === null) return null;
  return (
    <div
      className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
      role="status"
      data-testid="pdf-preview-image-warning"
    >
      {t('canvas.pdfImageLimit', { max: limit / 1_000_000 })}
    </div>
  );
}
