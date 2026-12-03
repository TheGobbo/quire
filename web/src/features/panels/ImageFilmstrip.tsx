import { Download } from '@/ui/icons';
import type { ImageDiagnostic } from '@/client/types';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';
import { imageTonePreview, rotationDegrees } from './artworkFraming';
import { shortAssetName } from './assetNames';
import styles from './ImagesDialog.module.css';
import { dpiSeverityLabel } from './inspectorWarnings';

function FilmstripItem({
  item,
  selected,
  onSelect,
}: {
  item: ImageDiagnostic;
  selected: boolean;
  onSelect: () => void;
}) {
  const { t } = useI18n();
  const thumbUrl = useAssetObjectUrl(item.asset_id);
  const tone = item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';

  return (
    <div role="listitem" className={styles.imageRailEntry}>
      <button
        type="button"
        className={`${styles.imageRailItem} ${selected ? styles.imageRailItemActive : ''}`}
        aria-current={selected ? 'true' : undefined}
        data-testid={`image-card-${item.asset_id}`}
        onClick={onSelect}
      >
        <span className={styles.imageRailThumbFrame}>
          {thumbUrl ? (
            <img
              src={thumbUrl}
              alt={item.caption_override || item.source_caption || shortAssetName(item.asset_id)}
              loading="lazy"
              decoding="async"
              className={styles.imageRailThumb}
              style={{
                filter: imageTonePreview(item).filter,
                transform: `rotate(${rotationDegrees(item.rotation)}deg)`,
              }}
            />
          ) : (
            <span className={styles.imageRailThumb} aria-hidden="true" />
          )}
        </span>
        <span className={styles.imageRailMeta}>
          <span className={styles.imageRailName} title={item.asset_id}>
            {shortAssetName(item.asset_id)}
          </span>
          <span className={styles.imageRailSub}>
            {item.placement === 'hidden' ? (
              <QBadge tone="neutral" testId={`image-dpi-${item.asset_id}`}>
                {t('images.placementHidden')}
              </QBadge>
            ) : (
              <>
                <QBadge tone={tone} testId={`image-dpi-${item.asset_id}`}>
                  {item.effective_dpi != null
                    ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
                    : item.severity === 'ok' && item.mime.toLowerCase() === 'image/svg+xml'
                      ? t('images.vector')
                      : dpiSeverityLabel(item.severity, t)}
                </QBadge>
                {item.placement === 'full_page_plate' && <span>{t('images.placementPlateShort')}</span>}
              </>
            )}
          </span>
        </span>
      </button>
    </div>
  );
}

/** The Images dialog rail: Download All, then one thumbnail card per image in the book. */
export function ImageFilmstrip({
  images,
  activeAssetId,
  onSelect,
}: {
  images: ImageDiagnostic[];
  activeAssetId: string | null;
  onSelect: (assetId: string) => void;
}) {
  const { t } = useI18n();
  const { downloadAllBookAssetsZip, structuralBusy } = useStudioShallow((s) => ({
    downloadAllBookAssetsZip: s.downloadAllBookAssetsZip,
    structuralBusy: s.structuralBusy,
  }));
  const hasBookIllustrations = images.some((i) => i.role === 'illustration');

  return (
    <div className={styles.imageRailColumn}>
      {hasBookIllustrations && (
        <div className={styles.imageRailActions}>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Download size={12} />}
            className={styles.downloadAllBtn}
            disabled={structuralBusy}
            testId="images-download-all"
            title={t('images.downloadAllTip')}
            onClick={() => void downloadAllBookAssetsZip()}
          >
            {t('images.downloadAll')}
          </QButton>
        </div>
      )}
      <div className={styles.imageRail} role="list" aria-label={t('images.openGallery')}>
        {images.map((item) => (
          <FilmstripItem
            key={item.asset_id}
            item={item}
            selected={activeAssetId === item.asset_id}
            onSelect={() => onSelect(item.asset_id)}
          />
        ))}
      </div>
    </div>
  );
}
