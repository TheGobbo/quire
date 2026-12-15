import { useCallback, useEffect, useId, useRef } from 'react';
import type { ImageBounds, ImagePlacement } from '@/client/types';
import { useI18n } from '@/i18n';
import { type LiveImageMetrics, printDimension, widthReadout } from './illustrationsModel';
import styles from './Illustrations.module.css';

export interface WidthTrackControlProps {
  askedPct: number;
  metrics: LiveImageMetrics;
  placement: ImagePlacement;
  capToNaturalSize: boolean;
  isSvg: boolean;
  isUnreadable: boolean;
  widthBounds: ImageBounds['width_percent'];
  disabled: boolean;
  linkedCap?: boolean;
  onDraft: (pct: number) => void;
  onCancel: () => void;
  onCommit: (pct: number) => void;
  onStepCommit: (pct: number) => void;
}

const WIDTH_STEP = 5;

function toTrackPct(val: number, min: number, max: number): number {
  if (max <= min) return 0;
  return Math.max(0, Math.min(100, ((val - min) / (max - min)) * 100));
}

/**
 * Zoned Width track (`illustrations/spec-r2.md` §2.6):
 * Draws every DPI mark, sharp/warn/danger fill segment, capped hatch, dotted overshoot,
 * and hold reason strictly from `ImageDiagnostic.limits` and `ContractBounds.image.width_percent`.
 */
export function WidthTrackControl({
  askedPct,
  metrics,
  placement,
  capToNaturalSize,
  isSvg,
  isUnreadable,
  widthBounds,
  disabled,
  linkedCap = false,
  onDraft,
  onCancel,
  onCommit,
  onStepCommit,
}: WidthTrackControlProps) {
  const { t, formatNumber } = useI18n();
  const rangeId = useId();
  const min = widthBounds.min;
  const max = widthBounds.max;
  const trackRef = useRef<HTMLDivElement | null>(null);
  const draggingRef = useRef(false);
  const latestValRef = useRef(askedPct);
  useEffect(() => {
    latestValRef.current = askedPct;
  }, [askedPct]);
  const cancelDrag = () => {
    if (!draggingRef.current) return;
    draggingRef.current = false;
    onCancel();
  };

  const clampStep = useCallback(
    (raw: number) => {
      const snapped = Math.round(raw / WIDTH_STEP) * WIDTH_STEP;
      return Math.max(min, Math.min(max, snapped));
    },
    [min, max],
  );

  const showLimits = !disabled && !isUnreadable && placement === 'inline' && metrics.printedMm != null;
  const showZones = showLimits && !isSvg && metrics.severity != null;
  const printedPct = Math.max(min, Math.min(max, metrics.printedPct));
  const askedClamped = Math.max(min, Math.min(max, askedPct));
  const held = showLimits && metrics.heldBy !== 'none' && askedClamped > metrics.printedPct + 0.05;

  const askedPos = toTrackPct(askedClamped, min, max);
  const printedPos = toTrackPct(printedPct, min, max);

  // Build ordered marks by width_pct ascending (highest DPI first = narrowest width first).
  const inlineMarks = showZones
    ? metrics.marks
        .filter((m): m is typeof m & { width_pct: number } => m.width_pct != null)
        .sort((a, b) => a.width_pct - b.width_pct)
    : [];
  const capMark = metrics.capMark;
  const pH = metrics.pageHeightPct;
  const heightTip = t('images.markHeightTip', { pct: printDimension(pH ?? metrics.printedPct, formatNumber) });

  // Build fill segments from min..printedPct.
  const fillSegments: Array<{
    start: number;
    end: number;
    tone: 'ok' | 'warn' | 'danger' | 'accent';
  }> = [];
  if (showZones && inlineMarks.length > 0) {
    let cursor = min;
    let currentTone: 'ok' | 'warn' | 'danger' = 'ok';
    for (const m of inlineMarks) {
      const bound = Math.min(printedPct, Math.max(min, m.width_pct));
      if (bound > cursor + 0.05) {
        fillSegments.push({
          start: toTrackPct(cursor, min, max),
          end: toTrackPct(bound, min, max),
          tone: currentTone,
        });
        cursor = bound;
      }
      currentTone = m.severity_below === 'critical' ? 'danger' : 'warn';
      if (cursor >= printedPct - 0.05) break;
    }
    if (printedPct > cursor + 0.05) {
      fillSegments.push({
        start: toTrackPct(cursor, min, max),
        end: toTrackPct(printedPct, min, max),
        tone: currentTone,
      });
    }
  } else if (!disabled) {
    fillSegments.push({ start: 0, end: printedPos, tone: 'accent' });
  }

  // Build background zones ahead of marks (warn zone, cap hatch/danger zone, page-height hatch).
  const bgZones: Array<{
    start: number;
    end: number;
    kind: 'warn' | 'danger' | 'hatch';
    tip: string;
  }> = [];
  if (showLimits) {
    for (let i = 0; i < inlineMarks.length; i += 1) {
      const m = inlineMarks[i];
      const nextEdge = i + 1 < inlineMarks.length ? inlineMarks[i + 1].width_pct : max;
      const startPct = Math.max(min, Math.min(max, m.width_pct));
      const endPct = Math.max(startPct, Math.min(max, nextEdge));
      if (endPct <= startPct + 0.1) continue;
      if (m.is_cap) {
        bgZones.push({
          start: toTrackPct(startPct, min, max),
          end: toTrackPct(endPct, min, max),
          kind: capToNaturalSize ? 'hatch' : 'danger',
          tip: t('images.markSoftTip', { pct: printDimension(m.width_pct, formatNumber) }),
        });
      } else {
        bgZones.push({
          start: toTrackPct(startPct, min, max),
          end: toTrackPct(endPct, min, max),
          kind: 'warn',
          tip: t('images.markSharpTip', { pct: printDimension(m.width_pct, formatNumber) }),
        });
      }
    }
    if (pH != null && pH < max) {
      const startPct = Math.max(min, Math.min(max, pH));
      bgZones.push({
        start: toTrackPct(startPct, min, max),
        end: 100,
        kind: 'hatch',
        tip: heightTip,
      });
    }
  }

  // Place tick numerals without collision (cap numeral placed first; skip < 12% track width apart).
  const placedNumerals: Array<{ pos: number; dpi: number }> = [];
  if (showZones) {
    const ordered = [...inlineMarks].sort((a, b) => Number(b.is_cap) - Number(a.is_cap));
    for (const m of ordered) {
      if (m.width_pct < min || m.width_pct > max) continue;
      const pos = toTrackPct(m.width_pct, min, max);
      if (placedNumerals.every((p) => Math.abs(p.pos - pos) >= 12)) {
        placedNumerals.push({ pos, dpi: m.dpi });
      }
    }
  }

  const readout = widthReadout(metrics, formatNumber);
  const thumbTone = !showZones
    ? 'accent'
    : metrics.severity === 'critical'
      ? 'danger'
      : metrics.severity === 'low'
        ? 'warn'
        : 'ok';

  // Width hold note (the one place "Held" text appears).
  let noteText: string | null = null;
  let noteTip: string | null = null;
  if (placement === 'full_page_plate') {
    noteText = t('images.widthByFit');
  } else if (showZones && metrics.heldBy === 'natural_dpi' && capMark) {
    noteText = t('images.heldNatural', { dpi: capMark.dpi });
    noteTip = t('images.heldNaturalTip', { dpi: capMark.dpi });
  } else if (showLimits && metrics.heldBy === 'page_height') {
    noteText = t('images.heldHeight');
    noteTip = heightTip;
  } else if (showZones && metrics.heldBy === 'minimum_size' && metrics.minWidthMm != null) {
    const mm = formatNumber(metrics.minWidthMm, 0);
    noteText = t('images.heldMinimum', { mm });
    noteTip = t('images.heldMinimumTip', { mm });
  }

  return (
    <div
      className={styles.widthBlock}
      data-disabled={disabled ? '' : undefined}
      data-q-tip={t('images.widthPercentTip')}
    >
      <div className={styles.widthHeader}>
        <label htmlFor={rangeId} className={styles.widthLabel}>
          {t('images.widthPercent')}
        </label>
        <span className={`${styles.widthReadout} q-mono`} data-testid="image-width-readout">
          {readout}
        </span>
      </div>

      <div
        ref={trackRef}
        className={styles.widthControl}
        data-testid="image-slider-width"
      >
        <div className={styles.widthTrackBase} data-testid="image-width-track">
          {bgZones.map((z, idx) => (
            <span
              key={idx}
              className={`${styles.widthZone} ${
                z.kind === 'danger'
                  ? styles.widthZoneDanger
                  : z.kind === 'hatch'
                    ? styles.widthZoneHatch
                    : styles.widthZoneWarn
              }`}
              style={{
                insetInlineStart: `${z.start}%`,
                width: `${Math.max(0, z.end - z.start)}%`,
              }}
              data-q-tip={z.tip}
            />
          ))}

          {fillSegments.map((seg, idx) => (
            <span
              key={idx}
              className={`${styles.widthFill} ${
                seg.tone === 'ok'
                  ? styles.widthFillOk
                  : seg.tone === 'warn'
                    ? styles.widthFillWarn
                    : seg.tone === 'danger'
                      ? styles.widthFillDanger
                      : styles.widthFillAccent
              } ${idx === 0 ? styles.widthFillFirst : ''}`}
              style={{
                insetInlineStart: `${seg.start}%`,
                width: `${Math.max(0, seg.end - seg.start)}%`,
              }}
            />
          ))}

          {held && (
            <span
              className={styles.widthOvershoot}
              style={{
                insetInlineStart: `${printedPos}%`,
                width: `${Math.max(0, askedPos - printedPos)}%`,
              }}
            />
          )}

          {showZones &&
            inlineMarks.map((m) => {
              if (m.width_pct < min || m.width_pct > max) return null;
              const pos = toTrackPct(m.width_pct, min, max);
              const isAccented = m.is_cap && (metrics.heldBy === 'natural_dpi' || linkedCap);
              return (
                <span
                  key={m.dpi}
                  className={`${styles.widthTick} ${isAccented ? styles.widthTickAccent : ''}`}
                  style={{ insetInlineStart: `${pos}%` }}
                  data-q-tip={
                    m.severity_below === 'critical'
                      ? t('images.markSoftTip', { pct: printDimension(m.width_pct, formatNumber) })
                      : t('images.markSharpTip', { pct: printDimension(m.width_pct, formatNumber) })
                  }
                />
              );
            })}

          {showLimits && pH != null && pH >= min && pH <= max && (
            <span
              className={`${styles.widthTick} ${
                metrics.heldBy === 'page_height' ? styles.widthTickAccent : ''
              }`}
              style={{ insetInlineStart: `${toTrackPct(pH, min, max)}%` }}
              data-q-tip={heightTip}
            />
          )}
        </div>

        <span
          className={`${styles.widthThumb} ${
            thumbTone === 'ok'
              ? styles.widthThumbOk
              : thumbTone === 'warn'
                ? styles.widthThumbWarn
                : thumbTone === 'danger'
                  ? styles.widthThumbDanger
                  : styles.widthThumbAccent
          }`}
          style={{ insetInlineStart: `${askedPos}%` }}
          data-testid="image-width-thumb"
          aria-hidden="true"
        />

        <input
          id={rangeId}
          type="range"
          min={min}
          max={max}
          step={WIDTH_STEP}
          value={askedClamped}
          disabled={disabled}
          aria-label={t('images.widthPercent')}
          aria-valuetext={readout}
          className={styles.widthRangeInput}
          onPointerDown={() => {
            draggingRef.current = true;
          }}
          onPointerUp={() => {
            if (draggingRef.current) {
              draggingRef.current = false;
              onCommit(latestValRef.current);
            }
          }}
          onPointerCancel={cancelDrag}
          onLostPointerCapture={cancelDrag}
          onChange={(e) => {
            const next = clampStep(Number(e.currentTarget.value));
            latestValRef.current = next;
            onDraft(next);
            if (!draggingRef.current) {
              onStepCommit(next);
            }
          }}
          onKeyDown={(e) => {
            if (disabled) return;
            if (e.shiftKey && (e.key === 'ArrowRight' || e.key === 'ArrowUp')) {
              e.preventDefault();
              const next = clampStep(askedClamped + WIDTH_STEP * 10);
              latestValRef.current = next;
              onDraft(next);
              onStepCommit(next);
            } else if (e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowDown')) {
              e.preventDefault();
              const next = clampStep(askedClamped - WIDTH_STEP * 10);
              latestValRef.current = next;
              onDraft(next);
              onStepCommit(next);
            }
          }}
        />
      </div>

      <div className={styles.widthNumerals} aria-hidden="true">
        {placedNumerals.map((n) => (
          <span
            key={n.dpi}
            className={`${styles.widthNumeral} q-mono`}
            style={{ insetInlineStart: `${n.pos}%` }}
          >
            {n.dpi}
          </span>
        ))}
      </div>

      <div className={styles.widthNoteRow}>
        <div className={styles.widthNoteSlot}>
          {noteText && (
            <span
              className={styles.compactNote}
              role="note"
              tabIndex={noteTip ? 0 : undefined}
              data-q-tip={noteTip ?? undefined}
              data-testid="image-width-note"
            >
              {noteText}
            </span>
          )}
        </div>
        <span className={`${styles.widthMm} q-mono`}>
          {metrics.printedMm != null && placement === 'inline' && !isUnreadable
            ? `${printDimension(metrics.printedMm, formatNumber)} ${t('unit.mm')}`
            : ''}
        </span>
      </div>
    </div>
  );
}
