import { useState } from 'react';
import type { ImageDiagnostic } from '@/client/types';
import { shortAssetName } from '@/features/panels/assetNames';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useI18n } from '@/i18n';
import { QBadge, type QBadgeTone, QButton, QSheet, QWindowedList } from '@/ui';
import { ChevronDown, Download, Upload } from '@/ui/icons';
import styles from './Illustrations.module.css';

const RAIL_PITCH_PX = 64;

function RailCard({
  item,
  selected,
  onSelect,
}: {
  item: ImageDiagnostic;
  selected: boolean;
  onSelect: (assetId: string) => void;
}) {
  const { t } = useI18n();
  const thumbUrl = useAssetObjectUrl(item.asset_id);
  const displayName = shortAssetName(item.export_name || item.asset_id);
  const isSvg = item.mime.toLowerCase() === 'image/svg+xml';
  const isHidden = item.placement === 'hidden';
  const badgeTone = isHidden
    ? 'neutral'
    : item.severity === 'critical'
      ? 'danger'
      : item.severity === 'low'
        ? 'warn'
        : 'ok';
  const badgeLabel = isHidden
    ? t('images.placementHidden')
    : isSvg
      ? t('images.vector')
      : item.effective_dpi != null
        ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
        : t('images.dpiLow');

  return (
    <div className={styles.railCardWrap} role="listitem">
      <button
        type="button"
        className={`${styles.railCard} ${selected ? styles.railCardSelected : ''}`}
        aria-current={selected ? 'true' : undefined}
        data-testid={`image-rail-card-${item.asset_id}`}
        onClick={() => onSelect(item.asset_id)}
      >
        <span className={styles.railThumb}>
          {thumbUrl ? <img src={thumbUrl} alt="" /> : null}
        </span>
        <span className={styles.railCardBody}>
          <span className={styles.railCardName}>{displayName}</span>
          <span className={styles.railCardMeta}>
            <QBadge tone={badgeTone}>{badgeLabel}</QBadge>
            {item.placement === 'full_page_plate' && (
              <span className={styles.railPlateTag}>{t('images.placementPlateShort')}</span>
            )}
          </span>
        </span>
      </button>
    </div>
  );
}

export interface IllustrationsRailProps {
  images: ImageDiagnostic[];
  selected: ImageDiagnostic;
  isPhone: boolean;
  /** Selected image's object URL for the phone picker trigger thumbnail. */
  previewUrl: string | null;
  dpiBadgeTone: QBadgeTone;
  dpiBadgeText: string;
  structuralBusy: boolean;
  /** True while a Replace All batch is staging or applying. */
  batchBusy: boolean;
  busyLabel: string | null;
  onSelect: (assetId: string) => void;
  onDownloadAll: () => void;
  /** Commits pending caption drafts; resolves false when a draft was refused. */
  commitCaption: () => Promise<boolean>;
  onOpenReplaceAllPicker: () => void;
}

/**
 * Image list with Download All and Replace All: a left rail on desktop and tablet, a picker
 * trigger plus full-height sheet on phone (§2.10).
 */
export function IllustrationsRail({
  images,
  selected,
  isPhone,
  previewUrl,
  dpiBadgeTone,
  dpiBadgeText,
  structuralBusy,
  batchBusy,
  busyLabel,
  onSelect,
  onDownloadAll,
  commitCaption,
  onOpenReplaceAllPicker,
}: IllustrationsRailProps) {
  const { t, formatNumber } = useI18n();
  const [pickerOpen, setPickerOpen] = useState(false);
  const railHeld = structuralBusy || batchBusy;

  if (isPhone) {
    return (
      <>
        <button
          type="button"
          className={styles.phonePickerTrigger}
          data-testid="images-phone-picker-trigger"
          onClick={() => setPickerOpen(true)}
        >
          <span className={styles.phonePickerThumb}>
            {previewUrl ? <img src={previewUrl} alt="" /> : null}
          </span>
          <span className={styles.phonePickerText}>
            <span className={styles.phonePickerName}>
              {shortAssetName(selected.export_name || selected.asset_id)}
            </span>
            <span className={`${styles.phonePickerPos} q-mono`}>
              {formatNumber(
                Math.max(1, images.findIndex((i) => i.asset_id === selected.asset_id) + 1),
                0,
              )}
              /{formatNumber(images.length, 0)}
            </span>
          </span>
          <QBadge tone={dpiBadgeTone}>{dpiBadgeText}</QBadge>
          <ChevronDown size={15} aria-hidden="true" />
        </button>

        <QSheet
          open={pickerOpen}
          size="full"
          layer="modal"
          onOpenChange={setPickerOpen}
          title={t('images.openGallery')}
          testId="images-picker-sheet"
          bodyScrollable={false}
          footer={
            <div className={styles.phonePickerFooter}>
              <QButton
                variant="secondary"
                size="sm"
                icon={<Download size={13} />}
                held={railHeld}
                title={railHeld && busyLabel ? busyLabel : t('images.downloadAllTip')}
                testId="images-download-all"
                onClick={onDownloadAll}
              >
                {t('images.downloadAll')}
              </QButton>
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                busy={batchBusy}
                held={!batchBusy && structuralBusy}
                title={railHeld && busyLabel ? busyLabel : t('images.replaceAllTip')}
                testId="images-replace-all"
                onClick={async () => {
                  const ok = await commitCaption();
                  if (!ok) return;
                  setPickerOpen(false);
                  onOpenReplaceAllPicker();
                }}
              >
                {t('images.replaceAll')}
              </QButton>
            </div>
          }
        >
          <QWindowedList
            items={images}
            rowHeight={RAIL_PITCH_PX}
            initialHeight={440}
            role="list"
            ariaLabel={t('images.openGallery')}
            className={styles.railList}
            testId="images-rail-list"
            itemKey={(img) => img.asset_id}
            renderItem={(img) => (
              <RailCard
                item={img}
                selected={img.asset_id === selected.asset_id}
                onSelect={(id) => {
                  setPickerOpen(false);
                  onSelect(id);
                }}
              />
            )}
          />
        </QSheet>
      </>
    );
  }

  return (
    <aside className={styles.rail} aria-label={t('images.openGallery')}>
      <div className={styles.railActions}>
        <QButton
          variant="secondary"
          size="xs"
          icon={<Download size={12} />}
          held={railHeld}
          title={railHeld && busyLabel ? busyLabel : t('images.downloadAllTip')}
          testId="images-download-all"
          className={styles.railActionBtn}
          onClick={onDownloadAll}
        >
          {t('images.downloadAll')}
        </QButton>
        <QButton
          variant="secondary"
          size="xs"
          icon={<Upload size={12} />}
          busy={batchBusy}
          held={!batchBusy && structuralBusy}
          title={railHeld && busyLabel ? busyLabel : t('images.replaceAllTip')}
          testId="images-replace-all"
          className={styles.railActionBtn}
          onClick={async () => {
            const ok = await commitCaption();
            if (!ok) return;
            onOpenReplaceAllPicker();
          }}
        >
          {t('images.replaceAll')}
        </QButton>
      </div>

      <QWindowedList
        items={images}
        rowHeight={RAIL_PITCH_PX}
        initialHeight={440}
        role="list"
        ariaLabel={t('images.openGallery')}
        className={styles.railList}
        testId="images-rail-list"
        itemKey={(img) => img.asset_id}
        renderItem={(img) => (
          <RailCard
            item={img}
            selected={img.asset_id === selected.asset_id}
            onSelect={onSelect}
          />
        )}
      />
    </aside>
  );
}
