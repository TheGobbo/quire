import { useState } from 'react';
import type { ImageDiagnostic } from '@/client/types';
import { shortAssetName } from '@/features/panels/assetNames';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { type Translate, useI18n } from '@/i18n';
import {
  type OptionsSubjectItem,
  QBadge,
  type QBadgeTone,
  QButton,
  QSheet,
  QWindowedList,
} from '@/ui';
import { ChevronDown, Download, TriangleAlert, Upload } from '@/ui/icons';
import styles from './Illustrations.module.css';

const RAIL_PITCH_PX = 64;

function thumbnail(item: ImageDiagnostic, url: string | null) {
  if (item.raster_overflow) return <TriangleAlert size={14} aria-hidden="true" />;
  return url ? <img src={url} alt="" /> : null;
}

/** Saved resolution badge for one image in the list (Hidden, Vector, or its effective DPI). */
function railBadge(item: ImageDiagnostic, t: Translate): { tone: QBadgeTone; label: string } {
  const isHidden = item.placement === 'hidden';
  const tone: QBadgeTone = isHidden
    ? 'neutral'
    : item.severity === 'critical'
      ? 'danger'
      : item.severity === 'low'
        ? 'warn'
        : 'ok';
  const label = isHidden
    ? t('images.placementHidden')
    : !item.raster_overflow && item.mime.toLowerCase() === 'image/svg+xml'
      ? t('images.vector')
      : item.effective_dpi != null
        ? t('images.dpiValue', { dpi: Math.floor(item.effective_dpi) })
        : t(item.raster_overflow ? 'images.statusTooLarge' : 'images.unreadable');
  return { tone, label };
}

/** Subject rows for the `QOptionsDialog` rail: one per image, its name and resolution badge. */
export function illustrationsRailItems(
  images: readonly ImageDiagnostic[],
  t: Translate,
): OptionsSubjectItem[] {
  return images.map((item) => {
    const badge = railBadge(item, t);
    return {
      id: item.asset_id,
      label: shortAssetName(item.export_name || item.asset_id),
      userText: true,
      meta: <QBadge tone={badge.tone}>{badge.label}</QBadge>,
      testId: `image-rail-card-${item.asset_id}`,
    };
  });
}

export interface IllustrationsRailActionsProps {
  /** `rail`: stacked full-width buttons above the list; `sheet`: the phone picker sheet footer. */
  placement: 'rail' | 'sheet';
  structuralBusy: boolean;
  /** True while a Replace All batch is staging or applying. */
  batchBusy: boolean;
  busyLabel: string | null;
  onDownloadAll: () => void;
  /** Commits pending caption drafts and opens the Replace All file picker. */
  onReplaceAll: () => void;
}

/** Download All and Replace All, shared by the desktop rail and the phone picker sheet. */
export function IllustrationsRailActions({
  placement,
  structuralBusy,
  batchBusy,
  busyLabel,
  onDownloadAll,
  onReplaceAll,
}: IllustrationsRailActionsProps) {
  const { t } = useI18n();
  const held = structuralBusy || batchBusy;
  const size = placement === 'rail' ? 'xs' : 'sm';
  const iconSize = placement === 'rail' ? 12 : 13;
  const btnClass = placement === 'rail' ? styles.railActionBtn : undefined;
  return (
    <>
      <QButton
        variant="secondary"
        size={size}
        icon={<Download size={iconSize} />}
        held={held}
        title={held && busyLabel ? busyLabel : t('images.downloadAllTip')}
        testId="images-download-all"
        className={btnClass}
        onClick={onDownloadAll}
      >
        {t('images.downloadAll')}
      </QButton>
      <QButton
        variant="secondary"
        size={size}
        icon={<Upload size={iconSize} />}
        busy={batchBusy}
        held={!batchBusy && structuralBusy}
        title={held && busyLabel ? busyLabel : t('images.replaceAllTip')}
        testId="images-replace-all"
        className={btnClass}
        onClick={onReplaceAll}
      >
        {t('images.replaceAll')}
      </QButton>
    </>
  );
}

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
  const thumbUrl = useAssetObjectUrl(item.raster_overflow ? null : item.asset_id);
  const badge = railBadge(item, t);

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
          {thumbnail(item, thumbUrl)}
        </span>
        <span className={styles.railCardBody}>
          <span className={styles.railCardName} data-q-user-text="">
            {shortAssetName(item.export_name || item.asset_id)}
          </span>
          <span className={styles.railCardMeta}>
            <QBadge tone={badge.tone}>{badge.label}</QBadge>
            {item.placement === 'full_page_plate' && (
              <span className={styles.railPlateTag}>{t('images.placementPlateShort')}</span>
            )}
          </span>
        </span>
      </button>
    </div>
  );
}

export interface IllustrationsPhoneRailProps
  extends Omit<IllustrationsRailActionsProps, 'placement' | 'onReplaceAll'> {
  images: ImageDiagnostic[];
  selected: ImageDiagnostic;
  /** Selected image's object URL for the picker trigger thumbnail. */
  previewUrl: string | null;
  dpiBadgeTone: QBadgeTone;
  dpiBadgeText: string;
  onSelect: (assetId: string) => void;
  /** Commits pending caption drafts; resolves false when a draft was refused. */
  commitCaption: () => Promise<boolean>;
  onOpenReplaceAllPicker: () => void;
}

/**
 * Phone replacement for the subjects rail (§2.10): a picker trigger showing the selected image,
 * and a full-height sheet listing every image with Download All and Replace All.
 */
export function IllustrationsPhoneRail({
  images,
  selected,
  previewUrl,
  dpiBadgeTone,
  dpiBadgeText,
  onSelect,
  commitCaption,
  onOpenReplaceAllPicker,
  ...actions
}: IllustrationsPhoneRailProps) {
  const { t, formatNumber } = useI18n();
  const [pickerOpen, setPickerOpen] = useState(false);
  const position = Math.max(1, images.findIndex((i) => i.asset_id === selected.asset_id) + 1);

  return (
    <>
      <button
        type="button"
        className={styles.phonePickerTrigger}
        data-testid="images-phone-picker-trigger"
        onClick={() => setPickerOpen(true)}
      >
        <span className={styles.phonePickerThumb}>
          {thumbnail(selected, previewUrl)}
        </span>
        <span className={styles.phonePickerText}>
          <span className={styles.phonePickerName} data-q-user-text="">
            {shortAssetName(selected.export_name || selected.asset_id)}
          </span>
          <span className={`${styles.phonePickerPos} q-mono`}>
            {formatNumber(position, 0)}/{formatNumber(images.length, 0)}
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
            <IllustrationsRailActions
              {...actions}
              placement="sheet"
              onReplaceAll={async () => {
                const ok = await commitCaption();
                if (!ok) return;
                setPickerOpen(false);
                onOpenReplaceAllPicker();
              }}
            />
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
