import { RefreshCw } from '@/ui/icons';
import { useEffect, useState } from 'react';
import type { ImageDiagnostic, ImagePlacement } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QSelect,
  QSlider,
  QSwitch,
} from '@/ui';

function ImageCard({ item }: { item: ImageDiagnostic }) {
  const { t } = useI18n();
  const { client, configureImage } = useStudio();
  const [thumbUrl, setThumbUrl] = useState<string | null>(null);
  const [captionDraft, setCaptionDraft] = useState<string | null>(null);
  const caption = captionDraft ?? item.caption_override ?? '';

  useEffect(() => {
    if (!client) return;
    let active = true;
    let objectUrl: string | null = null;
    (async () => {
      try {
        const bin = await client.getAssetBytes(item.asset_id);
        if (!active) return;
        const blob = new Blob([new Uint8Array(bin.bytes)], { type: bin.mime });
        objectUrl = URL.createObjectURL(blob);
        setThumbUrl(objectUrl);
      } catch {
        if (active) setThumbUrl(null);
      }
    })();
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [client, item.asset_id]);

  const severityTone =
    item.severity === 'critical' ? 'danger' : item.severity === 'low' ? 'warn' : 'ok';
  const severityLabel =
    item.severity === 'critical'
      ? t('images.dpiCritical')
      : item.severity === 'low'
        ? t('images.dpiLow')
        : t('images.dpiOk');

  return (
    <section
      className={styles.imageCard}
      aria-label={item.asset_id}
      data-testid={`image-card-${item.asset_id}`}
    >
      {thumbUrl ? (
        <img
          src={thumbUrl}
          alt={item.caption_override ?? item.asset_id}
          className={styles.imageThumb}
          style={{
            filter: item.grayscale
              ? `grayscale(1) contrast(${item.contrast}) brightness(${1 + item.brightness})`
              : `contrast(${item.contrast}) brightness(${1 + item.brightness})`,
          }}
        />
      ) : (
        <div
          className={styles.imageThumb}
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            fontSize: 'var(--q-text-xs)',
            color: 'var(--q-ink-muted)',
          }}
        >
          {item.mime}
        </div>
      )}

      <div className={styles.blockCardHeader}>
        <strong
          style={{
            fontSize: 'var(--q-text-xs)',
            overflow: 'hidden',
            textOverflow: 'ellipsis',
            whiteSpace: 'nowrap',
          }}
          title={item.asset_id}
        >
          {item.asset_id}
        </strong>
        <QBadge tone={severityTone} testId={`image-dpi-${item.asset_id}`}>
          {item.effective_dpi ? `${Math.round(item.effective_dpi)} DPI` : severityLabel}
        </QBadge>
      </div>

      <div style={{ fontSize: '0.7rem', color: 'var(--q-ink-muted)' }}>
        {item.width_px && item.height_px
          ? `${item.width_px}×${item.height_px} px · ${Math.round(item.size_bytes / 1024)} KB`
          : `${Math.round(item.size_bytes / 1024)} KB`}
      </div>

      <QSelect
        label={t('images.placement')}
        value={item.placement}
        options={[
          { value: 'inline', label: t('images.placementInline') },
          { value: 'full_page_plate', label: t('images.placementPlate') },
          { value: 'hidden', label: t('images.placementHidden') },
        ]}
        onChange={(v) => void configureImage(item.asset_id, { placement: v as ImagePlacement })}
      />

      <QSwitch
        label={t('images.grayscale')}
        checked={item.grayscale}
        onChange={(checked) => void configureImage(item.asset_id, { grayscale: checked })}
      />

      <QSlider
        label={t('images.widthPercent')}
        value={item.width_percent}
        min={10}
        max={100}
        step={5}
        displayValue={`${item.width_percent}%`}
        onChange={(v) => void configureImage(item.asset_id, { width_percent: v })}
      />

      <QSlider
        label={t('images.contrast')}
        value={item.contrast}
        min={0.5}
        max={2.0}
        step={0.05}
        displayValue={`${item.contrast.toFixed(2)}×`}
        onChange={(v) => void configureImage(item.asset_id, { contrast: v })}
      />

      <QSlider
        label={t('images.brightness')}
        value={item.brightness}
        min={-0.5}
        max={0.5}
        step={0.05}
        displayValue={item.brightness >= 0 ? `+${item.brightness.toFixed(2)}` : item.brightness.toFixed(2)}
        onChange={(v) => void configureImage(item.asset_id, { brightness: v })}
      />

      <QCheckbox
        label={t('images.capNatural')}
        checked={item.cap_to_natural_size}
        onChange={(checked) => void configureImage(item.asset_id, { cap_to_natural_size: checked })}
      />

      <div className={styles.ribbonRow}>
        <div style={{ flex: 1 }}>
          <QInput
            label={t('images.captionOverride')}
            value={caption}
            onChange={setCaptionDraft}
            placeholder="Optional print caption"
          />
        </div>
        <QButton
          variant="secondary"
          size="xs"
          ariaLabel={`Save caption for ${item.asset_id}`}
          onClick={async () => {
            await configureImage(item.asset_id, {
              caption_override: caption.trim() || null,
            });
            setCaptionDraft(null);
          }}
        >
          {t('common.save')}
        </QButton>
      </div>
    </section>
  );
}

export function ImagesDialog() {
  const { t, tp } = useI18n();
  const { imagesModalOpen, setImagesModalOpen, images, refreshImages } = useStudio();

  return (
    <QDialog
      open={imagesModalOpen}
      onOpenChange={setImagesModalOpen}
      title={`${t('images.openGallery')} (${tp('images.countSummary', images.length)})`}
      wide
      testId="images-dialog"
      footer={
        <>
          <QButton
            variant="secondary"
            size="sm"
            ariaLabel="Refresh Images"
            icon={<RefreshCw size={14} />}
            onClick={() => void refreshImages()}
          >
            {t('common.refresh')}
          </QButton>
          <QButton variant="primary" size="sm" onClick={() => setImagesModalOpen(false)}>
            {t('common.close')}
          </QButton>
        </>
      }
    >
      {images.length === 0 ? (
        <div style={{ color: 'var(--q-ink-muted)', fontSize: 'var(--q-text-sm)' }}>
          {t('images.empty')}
        </div>
      ) : (
        <div className={styles.imageGrid}>
          {images.map((item) => (
            <ImageCard key={item.asset_id} item={item} />
          ))}
        </div>
      )}
    </QDialog>
  );
}
