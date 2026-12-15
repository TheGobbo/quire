import { useId } from 'react';
import type { ImageDiagnostic, ImageSpecPatch } from '@/client/types';
import { imageWarningHint } from '@/features/panels/inspectorWarnings';
import { type I18nContextValue, useI18n } from '@/i18n';
import { previewLinkAttrs, QBadge, type QBadgeTone, QSectionHeading, QSwitch } from '@/ui';
import { TriangleAlert } from '@/ui/icons';
import { widthReadout } from './illustrationsModel';
import type {
  ImagePreviewLink,
  ImageReadoutFlags,
  ImageSpecValues,
  LiveImageMetrics,
} from './illustrationsModel';
import styles from './Illustrations.module.css';

export interface ImageDpiBadge {
  tone: QBadgeTone;
  text: string;
}

/** Badge shown on the phone picker trigger, the phone readout strip, and the resolution block. */
export function imageDpiBadge(
  metrics: Pick<LiveImageMetrics, 'severity' | 'effectiveDpi'>,
  { isSvg, isHidden, isUnreadable, oversized }: ImageReadoutFlags,
  t: I18nContextValue['t'],
): ImageDpiBadge {
  const tone: QBadgeTone = isHidden || (!isSvg && !isUnreadable && metrics.effectiveDpi == null)
    ? 'neutral'
    : isSvg
      ? 'ok'
      : isUnreadable || metrics.severity === 'critical'
        ? 'danger'
        : metrics.severity === 'low'
          ? 'warn'
          : 'ok';
  const text = isHidden
    ? t('images.placementHidden')
    : isSvg
      ? t('images.vector')
      : isUnreadable
        ? t(oversized ? 'images.statusTooLarge' : 'images.unreadable')
        : metrics.effectiveDpi != null
          ? t('images.dpiValue', { dpi: Math.floor(metrics.effectiveDpi) })
          : t('images.dpiUnavailable');
  return { tone, text };
}

/** Meter geometry strictly from core-reported dpi_marks. */
function meterScaleFor(metrics: LiveImageMetrics): number | null {
  return metrics.highestMark ? metrics.highestMark.dpi * 1.5 : null;
}

function hasReading({ isSvg, isHidden, isUnreadable }: ImageReadoutFlags): boolean {
  return !isSvg && !isHidden && !isUnreadable;
}

function MeterFill({ metrics, flags }: { metrics: LiveImageMetrics; flags: ImageReadoutFlags }) {
  if (!hasReading(flags)) return null;
  const meterScale = meterScaleFor(metrics);
  const meterFillPct =
    metrics.effectiveDpi != null && meterScale !== null && meterScale > 0
      ? Math.max(0, Math.min(100, (metrics.effectiveDpi / meterScale) * 100))
      : 0;
  return (
    <span
      className={`${styles.meterFill} ${
        metrics.severity === 'critical'
          ? styles.meterFillDanger
          : metrics.severity === 'low'
            ? styles.meterFillWarn
            : styles.meterFillOk
      }`}
      style={{ width: `${meterFillPct}%` }}
    />
  );
}

export interface PhoneReadoutStripProps {
  metrics: LiveImageMetrics;
  flags: ImageReadoutFlags;
  isPlate: boolean;
  dpiBadge: ImageDpiBadge;
  /** The print-resolution advice while the picture prints soft: the badge then carries the warning. */
  dpiHint: string | null;
  onActivate: () => void;
}

/** Phone 36px readout strip under the pinned stage (taps scroll to the Width & Resolution block). */
export function PhoneReadoutStrip({
  metrics,
  flags,
  isPlate,
  dpiBadge,
  dpiHint,
  onActivate,
}: PhoneReadoutStripProps) {
  const { t, formatNumber } = useI18n();
  return (
    <button
      type="button"
      className={styles.phoneReadoutStrip}
      data-testid="images-phone-readout-strip"
      onClick={onActivate}
    >
      <span className={`${styles.phoneReadoutWidth} q-mono`}>
        {isPlate
          ? t('images.placementPlateShort')
          : `${t('common.width')} ${widthReadout(metrics, formatNumber)}`}
      </span>
      <span className={styles.phoneReadoutMeter} aria-hidden="true">
        <MeterFill metrics={metrics} flags={flags} />
      </span>
      {dpiHint ? (
        <span data-q-tip={dpiHint} data-testid="image-dpi-hint">
          <QBadge tone={dpiBadge.tone}>
            <TriangleAlert size={11} className={styles.stageDpiNoticeMark} />
            {dpiBadge.text}
          </QBadge>
          <span className="q-sr-only">{dpiHint}</span>
        </span>
      ) : (
        <QBadge tone={dpiBadge.tone}>{dpiBadge.text}</QBadge>
      )}
    </button>
  );
}

/** The print-resolution advice for the image as it is drafted now, or `null` while it is sharp. */
export function imageDpiHint(
  item: ImageDiagnostic,
  values: ImageSpecValues,
  metrics: LiveImageMetrics,
  t: I18nContextValue['t'],
  widthMin: number,
  formatNumber: I18nContextValue['formatNumber'],
): string | null {
  if (metrics.severity == null) {
    return item.unreadable || item.raster_overflow ? imageWarningHint(item, t) : null;
  }
  return imageWarningHint(
    {
      ...item,
      effective_dpi: metrics.effectiveDpi,
      effective_width_percent: metrics.printedPct,
      severity: metrics.severity,
      zoom: values.zoom,
      plate_fit: values.plateFit,
      placement: values.placement,
      cap_to_natural_size: values.capToNaturalSize,
    },
    t,
    { widthPercent: values.widthPercent, heldBy: metrics.heldBy, widthMin, formatNumber },
  );
}

export interface StageDpiNoticeProps {
  hint: string | null;
  dpiBadge: ImageDpiBadge;
}

/**
 * The resolution warning on the preview's corner, present on both stage views while the picture
 * prints soft. It floats over the stage, so its arrival and departure never move the settings or
 * the figure; the advice is its hover, focus and long-press tip.
 */
export function StageDpiNotice({ hint, dpiBadge }: StageDpiNoticeProps) {
  if (!hint) return null;
  return (
    <span
      className={styles.stageDpiNotice}
      role="note"
      tabIndex={0}
      data-q-tip={hint}
      data-testid="image-dpi-hint"
    >
      <QBadge tone={dpiBadge.tone}>
        <TriangleAlert size={11} className={styles.stageDpiNoticeMark} />
        {dpiBadge.text}
      </QBadge>
      <span className="q-sr-only">{hint}</span>
    </span>
  );
}

export interface ResolutionBlockProps {
  capDpi: number | null;
  dpiHint: string | null;
  values: ImageSpecValues;
  metrics: LiveImageMetrics;
  flags: ImageReadoutFlags;
  isPlate: boolean;
  dpiBadge: ImageDpiBadge;
  onCommit: (patch: ImageSpecPatch) => void;
}

/** Resolution heading, DPI badge, DPI meter, and the natural-size cap switch. */
export function ResolutionBlock({
  capDpi,
  dpiHint,
  values,
  metrics,
  flags,
  isPlate,
  dpiBadge,
  onCommit,
}: ResolutionBlockProps) {
  const { t } = useI18n();
  const capReasonId = useId();
  const { isSvg, isHidden, isUnreadable } = flags;
  const capDisabled = isPlate || isHidden || isUnreadable;
  const capReason = isPlate && capDpi !== null ? t('images.capInlineOnly', { dpi: capDpi }) : null;

  return (
    <div className={styles.resolutionBlock} {...previewLinkAttrs<ImagePreviewLink>('cap')}>
      <div className={styles.resolutionHead}>
        <QSectionHeading>{t('images.resolution')}</QSectionHeading>
        <span
          role="note"
          tabIndex={dpiHint ? 0 : undefined}
          data-q-tip={dpiHint ?? undefined}
          data-q-tip-place="above"
          className={styles.dpiBadgeWrap}
          data-testid="image-dpi-badge"
        >
          <QBadge tone={dpiBadge.tone}>{dpiBadge.text}</QBadge>
        </span>
      </div>

      {!isSvg && (
        <>
          <ResolutionMeter metrics={metrics} flags={flags} />
          <div className={styles.capSwitchRow}>
            <QSwitch
              label={capDpi !== null ? t('images.capNatural', { dpi: capDpi }) : t('images.resolution')}
              checked={values.capToNaturalSize}
              disabled={capDisabled || capDpi === null}
              title={capDpi !== null ? t('images.capNaturalTip', { dpi: capDpi }) : undefined}
              ariaDescribedBy={capReason ? capReasonId : undefined}
              testId="image-cap-natural-switch"
              onChange={(cap_to_natural_size) => onCommit({ cap_to_natural_size })}
            />
            {capReason && (
              <span id={capReasonId} className={styles.compactNote} role="note">
                {capReason}
              </span>
            )}
          </div>
        </>
      )}
    </div>
  );
}

function ResolutionMeter({ metrics, flags }: Pick<ResolutionBlockProps, 'metrics' | 'flags'>) {
  const { t } = useI18n();
  const showReading = hasReading(flags) && metrics.severity != null;

  const meterScale = meterScaleFor(metrics);
  const meterMarks = [...metrics.marks].sort((a, b) => a.dpi - b.dpi);

  return (
    <div
      className={styles.meterWrap}
      role="img"
      aria-label={t('images.resolution')}
      data-empty={showReading ? undefined : ''}
    >
      <div className={styles.meterTrack}>
        {meterMarks.length > 0 && meterScale !== null && meterScale > 0 && (
          <>
            <span
              className={styles.meterZoneDanger}
              style={{
                insetInlineStart: '0%',
                width: `${(meterMarks[0].dpi / meterScale) * 100}%`,
              }}
            />
            {meterMarks.length > 1 && (
              <span
                className={styles.meterZoneWarn}
                style={{
                  insetInlineStart: `${(meterMarks[0].dpi / meterScale) * 100}%`,
                  width: `${((meterMarks[meterMarks.length - 1].dpi - meterMarks[0].dpi) / meterScale) * 100}%`,
                }}
              />
            )}
            <span
              className={styles.meterZoneOk}
              style={{
                insetInlineStart: `${(meterMarks[meterMarks.length - 1].dpi / meterScale) * 100}%`,
                width: `${Math.max(0, 100 - (meterMarks[meterMarks.length - 1].dpi / meterScale) * 100)}%`,
              }}
            />
          </>
        )}

        <MeterFill metrics={metrics} flags={flags} />

        {showReading &&
          meterScale !== null &&
          meterScale > 0 &&
          meterMarks.map((m) => (
            <span
              key={m.dpi}
              className={`${styles.meterTick} ${
                m.is_cap && metrics.heldBy === 'natural_dpi' ? styles.meterTickAccent : ''
              }`}
              style={{ insetInlineStart: `${(m.dpi / meterScale) * 100}%` }}
            />
          ))}
      </div>
      <div className={styles.meterNumerals} aria-hidden="true">
        {showReading &&
          meterScale !== null &&
          meterScale > 0 &&
          meterMarks.map((m) => (
            <span
              key={m.dpi}
              className={`${styles.meterNumeral} q-mono`}
              style={{ insetInlineStart: `${(m.dpi / meterScale) * 100}%` }}
            >
              {m.dpi}
            </span>
          ))}
      </div>
    </div>
  );
}
