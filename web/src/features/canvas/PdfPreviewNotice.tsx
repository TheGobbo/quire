import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { MEMORY_PROFILE_VIEW } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

export function PdfPreviewNotice({
  locations, missingResource,
}: {
  locations: string[];
  missingResource?: boolean;
}) {
  const { t } = useI18n();
  const limit = useStudioSelector((s) => MEMORY_PROFILE_VIEW[s.memoryProfile].maxPdfPixels);
  if (!locations.length && !missingResource) return null;
  return (
    <div
      className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
      role="status"
    >
      {missingResource && (
        <span data-testid="pdf-preview-resource-warning">{t('canvas.pdfMissingResource')}</span>
      )}
      {locations.length > 0 && (
        <span data-testid="pdf-preview-image-warning">
          <strong>{locations.join(' · ')}</strong> · {t('canvas.pdfImageLimit', { max: limit / 1_000_000 })}
        </span>
      )}
    </div>
  );
}
