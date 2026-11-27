import { Download, Layers, RefreshCw, RotateCcw, Ruler, SlidersHorizontal } from '@/ui/icons';
import { useRef, useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type {
  BlankPlacement,
  DuplexMode,
  FlipEdge,
  ImpositionFormat,
  ImpositionSpec,
  MarkLineStyle,
  MarkTone,
  PageDirection,
  PagePositioning,
  ScalingMode,
  SewingMarkStyle,
  SewingMarksMode,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  QInput,
  QNumberInput,
  QSegmentedControl,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

const SHEET_PRESETS = [
  { id: 'a4', label: 'A4 (297×210 mm)', w: 297, h: 210 },
  { id: 'a4-p', label: 'A4 Portrait (210×297)', w: 210, h: 297 },
  { id: 'letter', label: 'Letter (279×216 mm)', w: 279.4, h: 215.9 },
  { id: 'letter-p', label: 'Letter Portrait (216×279)', w: 215.9, h: 279.4 },
  { id: 'legal', label: 'Legal (356×216 mm)', w: 355.6, h: 215.9 },
  { id: 'a3', label: 'A3 (420×297 mm)', w: 420, h: 297 },
  { id: 'a3-p', label: 'A3 Portrait (297×420)', w: 297, h: 420 },
  { id: 'tabloid', label: 'Tabloid (432×279 mm)', w: 431.8, h: 279.4 },
] as const;

function parseCustomSigDraft(raw: string): { list: number[] | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { list: null, error: null };
  const parts = trimmed.split(/[\s,]+/).filter(Boolean);
  const out: number[] = [];
  for (const p of parts) {
    if (!/^\d+$/.test(p)) {
      return { list: null, error: `Invalid sheet count "${p}" — use comma-separated integers (e.g. 4, 4, 3)` };
    }
    const n = Number(p);
    if (n < 1 || n > 64) {
      return { list: null, error: `Each signature must be between 1 and 64 sheets (got ${n})` };
    }
    out.push(n);
  }
  return { list: out.length > 0 ? out : null, error: null };
}

function validatePageRangeDraft(
  raw: string,
  maxPages: number | null,
): { normalized: string | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { normalized: null, error: null };

  const segments = trimmed.split(',');
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) {
      return { normalized: null, error: 'Remove empty comma-separated entries (e.g. "1-8, 12-16")' };
    }
    if (seg.includes('-')) {
      const bounds = seg.split('-');
      if (bounds.length !== 2) {
        return { normalized: null, error: `Invalid range "${seg}" — use start-end (e.g. 1-16)` };
      }
      const startStr = bounds[0].trim();
      const endStr = bounds[1].trim();
      if (!/^\d+$/.test(startStr)) {
        return { normalized: null, error: `Invalid start page in "${seg}" — use positive numbers` };
      }
      const start = Number(startStr);
      if (start < 1) {
        return { normalized: null, error: 'Page numbers start at 1' };
      }
      if (endStr === '') {
        if (maxPages !== null && start > maxPages) {
          return {
            normalized: null,
            error: `Page ${start} exceeds this document's ${maxPages} pages`,
          };
        }
        continue;
      }
      if (!/^\d+$/.test(endStr)) {
        return { normalized: null, error: `Invalid end page in "${seg}" — use positive numbers` };
      }
      const end = Number(endStr);
      if (end < start) {
        return {
          normalized: null,
          error: `Reversed range "${seg}" — start page must be ≤ end page`,
        };
      }
      if (maxPages !== null && end > maxPages) {
        return {
          normalized: null,
          error: `Page ${end} exceeds this document's ${maxPages} pages`,
        };
      }
    } else {
      if (!/^\d+$/.test(seg)) {
        return { normalized: null, error: `Invalid page "${seg}" — use numbers or ranges like 1-16` };
      }
      const n = Number(seg);
      if (n < 1) {
        return { normalized: null, error: 'Page numbers start at 1' };
      }
      if (maxPages !== null && n > maxPages) {
        return {
          normalized: null,
          error: `Page ${n} exceeds this document's ${maxPages} pages`,
        };
      }
    }
  }
  return { normalized: trimmed, error: null };
}

type ImposePreviewMode = 'front' | 'back' | 'folding';

function ImpositionSchematic({
  imp,
  totalSheetsEst,
}: {
  imp: ImpositionSpec;
  totalSheetsEst: number;
}) {
  const [viewMode, setViewMode] = useState<ImposePreviewMode>('front');
  const format = imp.format ?? 'folio';
  const isRtl = imp.page_direction === 'rtl';
  const isPortrait = imp.sheet_height_mm > imp.sheet_width_mm;
  const aspect = Math.max(0.55, Math.min(1.85, imp.sheet_width_mm / Math.max(1, imp.sheet_height_mm)));

  const boxMaxW = 330;
  const boxMaxH = 228;
  let sheetW = boxMaxW;
  let sheetH = sheetW / aspect;
  if (sheetH > boxMaxH) {
    sheetH = boxMaxH;
    sheetW = sheetH * aspect;
  }
  const ox = (378 - sheetW) / 2;
  const oy = (256 - sheetH) / 2;

  const cols = format === 'octavo' ? 4 : 2;
  const rows = format === 'folio' ? 1 : 2;
  const pagesPerSheet = format === 'octavo' ? 16 : format === 'quarto' ? 8 : 4;

  // Front & Back 1-based page labels for a 1-sheet signature (matches engine 3D folding matrices).
  const cells: Array<{ col: number; row: number; label: string; rot180: boolean }> = [];
  const showingBack = viewMode === 'back';
  const backFlipRot180 =
    showingBack &&
    ((!isPortrait && imp.flip_edge === 'long_edge') ||
      (isPortrait && imp.flip_edge === 'short_edge'));

  if (format === 'folio') {
    const labels = showingBack
      ? isRtl
        ? ['3', '2']
        : ['2', '3']
      : isRtl
        ? ['1', '4']
        : ['4', '1'];
    cells.push(
      { col: 0, row: 0, label: labels[0], rot180: backFlipRot180 },
      { col: 1, row: 0, label: labels[1], rot180: backFlipRot180 },
    );
  } else if (format === 'quarto') {
    const bot = showingBack
      ? isRtl
        ? ['7', '2']
        : ['2', '7']
      : isRtl
        ? ['1', '8']
        : ['8', '1'];
    const top = showingBack
      ? isRtl
        ? ['6', '3']
        : ['3', '6']
      : isRtl
        ? ['4', '5']
        : ['5', '4'];
    cells.push(
      { col: 0, row: 0, label: bot[0], rot180: backFlipRot180 },
      { col: 1, row: 0, label: bot[1], rot180: backFlipRot180 },
      { col: 0, row: 1, label: top[0], rot180: !backFlipRot180 },
      { col: 1, row: 1, label: top[1], rot180: !backFlipRot180 },
    );
  } else {
    const bot = showingBack
      ? isRtl
        ? ['15', '2', '3', '14']
        : ['2', '15', '14', '3']
      : isRtl
        ? ['1', '16', '13', '4']
        : ['4', '13', '16', '1'];
    const top = showingBack
      ? isRtl
        ? ['10', '7', '6', '11']
        : ['7', '10', '11', '6']
      : isRtl
        ? ['8', '9', '12', '5']
        : ['5', '12', '9', '8'];
    for (let c = 0; c < 4; c++) {
      cells.push({ col: c, row: 0, label: bot[c], rot180: backFlipRot180 });
      cells.push({ col: c, row: 1, label: top[c], rot180: !backFlipRot180 });
    }
  }

  const marginPx = Math.min(
    Math.min(sheetW, sheetH) * 0.24,
    ((imp.sheet_margin_mm ?? 0) / Math.max(1, imp.sheet_width_mm)) * sheetW,
  );

  // Inner printable sheet area strictly inside outer sheet margin.
  const safeX = ox + marginPx;
  const safeY = oy + marginPx;
  const safeW = Math.max(24, sheetW - marginPx * 2);
  const safeH = Math.max(24, sheetH - marginPx * 2);
  const innerW = safeW / cols;
  const innerH = safeH / rows;

  // Spine fold X lines in SVG coordinates (aligned to cell grid inside safe margin).
  const primarySpineX =
    format === 'octavo' ? safeX + (isRtl ? safeW * 0.25 : safeW * 0.75) : safeX + safeW * 0.5;
  const sewing = imp.sewing_marks ?? {
    mode: 'none' as SewingMarksMode,
    stations: 5,
    margin_mm: 15,
    tape_width_mm: 0,
    style: 'crosshair' as SewingMarkStyle,
  };
  const sewingStyle: SewingMarkStyle = sewing.style ?? 'crosshair';
  const markTone: MarkTone = imp.mark_tone ?? 'black';
  const markLineStyle: MarkLineStyle = imp.mark_line_style ?? 'solid';
  const markStrokeColor =
    markTone === 'light_gray' ? '#a69d90' : markTone === 'dark_gray' ? '#635b52' : '#1f1b18';
  const markDash =
    markLineStyle === 'dotted' ? '1.4 2.4' : markLineStyle === 'dashed' ? '4.5 3' : undefined;
  const showSewing = sewing.mode !== 'none';

  // Compute sewing dot Y positions on the bottom-row spine segment in SVG space.
  const segTop = rows === 2 ? safeY + innerH : safeY;
  const segBot = safeY + safeH;
  const segH = Math.max(24, segBot - segTop);
  const scaleMmToSvg = sheetH / Math.max(1, imp.sheet_height_mm);
  const endInset = Math.min(segH * 0.35, sewing.margin_mm * scaleMmToSvg);
  const stations = Math.max(2, Math.min(12, sewing.stations));
  const span = Math.max(4, segH - 2 * endInset);
  const step = span / (stations - 1);
  const halfTape = Math.min(step * 0.4, (sewing.tape_width_mm * 0.5) * scaleMmToSvg);
  const sewingYs: number[] = [];
  if (showSewing) {
    for (let i = 0; i < stations; i++) {
      const cy = segTop + endInset + i * step;
      const isKettle = i === 0 || i === stations - 1;
      if (!isKettle && halfTape > 1.2) {
        sewingYs.push(cy - halfTape, cy + halfTape);
      } else {
        sewingYs.push(cy);
      }
    }
  }

  const duplexMode = imp.duplex_mode ?? 'duplex';
  const formatLabel =
    format === 'quarto'
      ? 'Quarto 4-up · 8 pp/sh'
      : format === 'octavo'
        ? 'Octavo 8-up · 16 pp/sh'
        : 'Folio 2-up · 4 pp/sh';

  const estSigs = imp.custom_signatures?.length
    ? imp.custom_signatures.length
    : Math.max(1, Math.ceil(totalSheetsEst / Math.max(1, imp.sheets_per_signature)));
  const shownSigCount = Math.min(6, estSigs);
  const layersPerSig = Math.min(5, Math.max(1, imp.sheets_per_signature));

  return (
    <div className={styles.bookOptPreviewPane} data-testid="impose-options-preview">
      <div className={styles.bookOptPreviewHeader}>
        <span className={styles.bookOptPreviewLabel}>
          {imp.sheet_width_mm.toFixed(0)} × {imp.sheet_height_mm.toFixed(0)} mm (
          {isPortrait ? 'Portrait' : 'Landscape'})
        </span>
        <QSegmentedControl<ImposePreviewMode>
          ariaLabel="Imposition preview view"
          value={viewMode}
          testId="impose-preview-mode"
          onChange={setViewMode}
          options={[
            { value: 'front', label: 'Front', testId: 'impose-preview-front' },
            { value: 'back', label: 'Back', testId: 'impose-preview-back' },
            { value: 'folding', label: 'Signatures', testId: 'impose-preview-folding' },
          ]}
        />
      </div>

      <div className={styles.bookOptPreviewStage}>
        {viewMode === 'folding' ? (
          <svg
            viewBox="0 0 378 256"
            className={styles.bookOptSvgLarge}
            role="img"
            aria-label={`Signature folding stack preview (${estSigs} signatures)`}
          >
            {/* Visual stack of folded signatures viewed from the head edge */}
            <text
              x={189}
              y={26}
              textAnchor="middle"
              fontSize={11.5}
              fontWeight={650}
              fill="var(--q-ink-primary, #f0ece4)"
            >
              {estSigs === 1
                ? `Single Booklet · ${totalSheetsEst} nested ${totalSheetsEst === 1 ? 'sheet' : 'sheets'}`
                : `${estSigs} Signatures · ${imp.sheets_per_signature} ${imp.sheets_per_signature === 1 ? 'sheet' : 'sheets'}/sig (${imp.sheets_per_signature * pagesPerSheet} pp/sig)`}
            </text>
            <text
              x={189}
              y={44}
              textAnchor="middle"
              fontSize={9.5}
              fill="var(--q-ink-secondary, #b8b0a4)"
            >
              {imp.balance_signatures ? 'Balanced gatherings' : 'Uniform gatherings'} ·{' '}
              {formatLabel} · {totalSheetsEst} total sheets
            </text>

            {/* Draw up to 6 folded V-shaped signatures stacked horizontally */}
            {Array.from({ length: shownSigCount }, (_, sIdx) => {
              const totalBlockW = shownSigCount * 42 + (shownSigCount - 1) * 8;
              const baseX = (378 - totalBlockW) / 2 + sIdx * 50;
              return (
                <g key={sIdx}>
                  {Array.from({ length: layersPerSig }, (_, lIdx) => {
                    const inset = lIdx * 3.5;
                    return (
                      <path
                        key={lIdx}
                        d={`M ${baseX + inset} 76 L ${baseX + 21} ${194 - inset * 1.4} L ${baseX + 42 - inset} 76`}
                        fill="none"
                        stroke={lIdx === 0 ? '#d8c9b4' : '#9c8f7d'}
                        strokeWidth={lIdx === 0 ? 2 : 1.25}
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    );
                  })}
                  <text
                    x={baseX + 21}
                    y={214}
                    textAnchor="middle"
                    fontSize={9}
                    fontWeight={600}
                    fill="var(--q-ink-secondary, #b8b0a4)"
                  >
                    S{sIdx + 1}
                  </text>
                </g>
              );
            })}

            {estSigs > shownSigCount && (
              <text
                x={189}
                y={236}
                textAnchor="middle"
                fontSize={9.5}
                fill="var(--q-ink-secondary, #b8b0a4)"
              >
                + {estSigs - shownSigCount} more signatures along the spine
              </text>
            )}
          </svg>
        ) : (
        <svg
          viewBox="0 0 378 256"
          className={styles.bookOptSvgLarge}
          role="img"
          aria-label={`Imposition fold schematic (${formatLabel}, ${viewMode})`}
        >
          {/* Physical sheet */}
          <rect
            x={ox}
            y={oy}
            width={sheetW}
            height={sheetH}
            rx={3}
            fill="#fbf8f1"
            stroke="#b9ae9c"
            strokeWidth={1.3}
          />

          {/* Placed page cells strictly inside outer sheet margin (reflects spine_aligned vs centered & fit vs original) */}
          {(() => {
            const isCentered = (imp.page_positioning ?? 'spine_aligned') === 'centered';
            const isFit = (imp.scaling_mode ?? 'original') === 'fit';
            const outerGap = isFit ? 2.5 : 6.5;
            const spineGap = isCentered ? outerGap : 1.2;
            const headGap = isCentered ? outerGap : 1.2;
            return cells.map((c) => {
              const svgRow = rows === 1 ? 0 : c.row === 1 ? 0 : 1;
              const x = safeX + c.col * innerW;
              const y = safeY + svgRow * innerH;
              const spineOnRight = c.col % 2 === 0;
              const padL = spineOnRight ? outerGap : spineGap;
              const padR = spineOnRight ? spineGap : outerGap;
              const padT = rows === 2 && svgRow === 1 ? headGap : outerGap;
              const padB = rows === 2 && svgRow === 0 ? headGap : outerGap;
              const rx = x + padL;
              const ry = y + padT;
              const rw = Math.max(8, innerW - padL - padR);
              const rh = Math.max(8, innerH - padT - padB);
              const cx = rx + rw * 0.5;
              const cy = ry + rh * 0.5;
              return (
                <g key={`${c.col}-${c.row}`}>
                  <rect
                    x={rx}
                    y={ry}
                    width={rw}
                    height={rh}
                    rx={2}
                    fill="#f2ece0"
                    stroke="#d6cab8"
                    strokeWidth={0.9}
                  />
                  <g transform={c.rot180 ? `rotate(180 ${cx} ${cy})` : undefined}>
                    <text
                      x={cx}
                      y={cy}
                      textAnchor="middle"
                      dominantBaseline="central"
                      fontSize={format === 'octavo' ? 11 : 14}
                      fontWeight={700}
                      fill="#2a241d"
                      fontFamily="var(--q-font-ui), system-ui, sans-serif"
                      style={{ fontVariantNumeric: 'lining-nums tabular-nums' }}
                    >
                      {c.label}
                    </text>
                    <line
                      x1={cx - rw * 0.22}
                      y1={cy - rh * 0.27}
                      x2={cx + rw * 0.22}
                      y2={cy - rh * 0.27}
                      stroke="#9c8f7d"
                      strokeWidth={1.2}
                    />
                  </g>
                </g>
              );
            });
          })()}

          {/* Outer non-printing margin inset guide when configured */}
          {marginPx > 0.5 && (
            <rect
              x={safeX}
              y={safeY}
              width={safeW}
              height={safeH}
              fill="none"
              stroke="#5b8def"
              strokeWidth={1}
              strokeDasharray="3 3"
            />
          )}

          {/* Non-printing schematic fold guides (muted so printed marks stay clearly distinct) */}
          {format === 'octavo' ? (
            <>
              <line
                x1={safeX + safeW * 0.25}
                y1={oy - 6}
                x2={safeX + safeW * 0.25}
                y2={oy + sheetH + 6}
                stroke="#c45c34"
                strokeOpacity={0.45}
                strokeWidth={1.1}
                strokeDasharray="4 4"
              />
              <line
                x1={safeX + safeW * 0.5}
                y1={oy - 6}
                x2={safeX + safeW * 0.5}
                y2={oy + sheetH + 6}
                stroke="#7e7468"
                strokeOpacity={0.45}
                strokeWidth={1}
                strokeDasharray="3 4"
              />
              <line
                x1={safeX + safeW * 0.75}
                y1={oy - 6}
                x2={safeX + safeW * 0.75}
                y2={oy + sheetH + 6}
                stroke="#c45c34"
                strokeOpacity={0.45}
                strokeWidth={1.1}
                strokeDasharray="4 4"
              />
            </>
          ) : (
            <line
              x1={safeX + safeW * 0.5}
              y1={oy - 6}
              x2={safeX + safeW * 0.5}
              y2={oy + sheetH + 6}
              stroke="#c45c34"
              strokeOpacity={0.45}
              strokeWidth={1.1}
              strokeDasharray="4 4"
            />
          )}

          {/* Horizontal head-bolt fold line for Quarto & Octavo */}
          {rows === 2 && (
            <line
              x1={ox - 6}
              y1={safeY + safeH * 0.5}
              x2={ox + sheetW + 6}
              y2={safeY + safeH * 0.5}
              stroke="#7e7468"
              strokeOpacity={0.45}
              strokeWidth={1}
              strokeDasharray="4 4"
            />
          )}

          {/* Live sewing station & kettle stitch marks along primary spine */}
          {showSewing &&
            sewingYs.map((sy, idx) => (
              <g key={idx}>
                {sewingStyle !== 'micro_dot' && (
                  <line
                    x1={primarySpineX - (sewingStyle === 'tick' ? 4.2 : 5)}
                    y1={sy}
                    x2={primarySpineX + (sewingStyle === 'tick' ? 4.2 : 5)}
                    y2={sy}
                    stroke={markStrokeColor}
                    strokeWidth={sewingStyle === 'tick' ? 1.05 : 1.2}
                  />
                )}
                {sewingStyle !== 'tick' && (
                  <circle
                    cx={primarySpineX}
                    cy={sy}
                    r={sewingStyle === 'micro_dot' ? 1.5 : 2.1}
                    fill={markStrokeColor}
                  />
                )}
              </g>
            ))}

          {/* Printed fold / spine-bounds marks: shown ONLY when actually enabled */}
          {(imp.fold_marks || imp.spine_bounds_marks) && (
            <g data-testid="schematic-printed-fold-marks">
              <line
                x1={primarySpineX}
                y1={oy + 2}
                x2={primarySpineX}
                y2={oy + 14}
                stroke={markStrokeColor}
                strokeWidth={1.3}
                strokeDasharray={markDash}
              />
              <line
                x1={primarySpineX}
                y1={oy + sheetH - 14}
                x2={primarySpineX}
                y2={oy + sheetH - 2}
                stroke={markStrokeColor}
                strokeWidth={1.3}
                strokeDasharray={markDash}
              />
            </g>
          )}
        </svg>
        )}
      </div>

      <div className={styles.bookOptChips}>
        <QBadge tone="accent">{formatLabel}</QBadge>
        <QBadge tone="neutral">{isRtl ? 'Right-bound (RTL)' : 'Left-bound (LTR)'}</QBadge>
        {duplexMode !== 'duplex' && (
          <QBadge tone="warn">
            {duplexMode === 'manual_duplex'
              ? imp.reverse_manual_backs === false
                ? 'Manual Duplex'
                : 'Manual Duplex (rev backs)'
              : duplexMode === 'fronts_only'
                ? 'Fronts only'
                : 'Backs only'}
          </QBadge>
        )}
        {(imp.scaling_mode ?? 'original') === 'fit' && <QBadge tone="ok">Fit to cell</QBadge>}
        {showSewing && (
          <QBadge tone="ok">
            {stations} stations
            {sewing.tape_width_mm > 0 ? ` · ${sewing.tape_width_mm}mm tapes` : ''}
          </QBadge>
        )}
        {imp.custom_signatures && imp.custom_signatures.length > 0 && (
          <QBadge tone="accent">Custom [{imp.custom_signatures.join(', ')}]</QBadge>
        )}
        {imp.page_range && <QBadge tone="warn">Pages {imp.page_range}</QBadge>}
      </div>
    </div>
  );
}

function CustomSigsField({
  savedValue,
  onPatch,
}: {
  savedValue: number[] | null | undefined;
  onPatch: (patch: Parameters<ReturnType<typeof useStudio>['updateImposition']>[0]) => void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(savedValue?.join(', ') ?? '');
  const parsed = parseCustomSigDraft(draft);

  return (
    <div className={styles.optField} data-q-tip={t('impose.customSigsHint')}>
      <label className={styles.optLabel}>{t('impose.customSigs')}</label>
      <div className={styles.ribbonRow}>
        <QInput
          value={draft}
          placeholder="e.g. 4, 4, 3"
          title={t('impose.customSigsHint')}
          ariaLabel={t('impose.customSigs')}
          testId="input-custom-signatures"
          onChange={setDraft}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={Boolean(parsed.error)}
          testId="btn-apply-custom-sigs"
          onClick={() => onPatch({ custom_signatures: parsed.list })}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && savedValue.length > 0 && (
          <QButton
            variant="ghost"
            size="xs"
            testId="btn-clear-custom-sigs"
            onClick={() => {
              setDraft('');
              onPatch({ custom_signatures: null });
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${styles.optHint} ${styles.optHintError}`}
          role="alert"
          data-testid="custom-sigs-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}

function PageRangeField({
  savedValue,
  compiledTotalPages,
  onPatch,
}: {
  savedValue: string | null | undefined;
  compiledTotalPages: number | null;
  onPatch: (patch: Parameters<ReturnType<typeof useStudio>['updateImposition']>[0]) => void;
}) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(savedValue ?? '');
  const parsed = validatePageRangeDraft(draft, compiledTotalPages);

  return (
    <div className={styles.optField} data-q-tip={t('impose.pageRangeHint')}>
      <label className={styles.optLabel}>{t('impose.pageRange')}</label>
      <div className={styles.ribbonRow}>
        <QInput
          value={draft}
          placeholder="All pages (e.g. 1-16)"
          title={t('impose.pageRangeHint')}
          ariaLabel={t('impose.pageRange')}
          testId="input-page-range"
          onChange={setDraft}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={Boolean(parsed.error)}
          testId="btn-apply-page-range"
          onClick={() => onPatch({ page_range: parsed.normalized })}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && (
          <QButton
            variant="ghost"
            size="xs"
            testId="btn-clear-page-range"
            onClick={() => {
              setDraft('');
              onPatch({ page_range: null });
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${styles.optHint} ${styles.optHintError}`}
          role="alert"
          data-testid="page-range-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}

type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

function ImposeOptionsBody({
  imp,
  totalSheetsEst,
  compiledTotalPages,
  planWarnings,
  resetNonce,
  onPatch,
}: {
  imp: ImpositionSpec;
  totalSheetsEst: number;
  compiledTotalPages: number | null;
  planWarnings: string[];
  resetNonce: number;
  onPatch: (patch: Parameters<ReturnType<typeof useStudio>['updateImposition']>[0]) => void;
}) {
  const { t } = useI18n();
  const [customResetNonce, setCustomResetNonce] = useState(0);

  const format = imp.format ?? 'folio';
  const duplexMode = imp.duplex_mode ?? 'duplex';
  const scalingMode = imp.scaling_mode ?? 'original';
  const positioning = imp.page_positioning ?? 'spine_aligned';
  const sewing = imp.sewing_marks ?? {
    mode: 'none' as SewingMarksMode,
    stations: 5,
    margin_mm: 15,
    tape_width_mm: 0,
  };
  const isPortrait = imp.sheet_height_mm > imp.sheet_width_mm;

  const hasCustom = Boolean(imp.custom_signatures && imp.custom_signatures.length > 0);
  const bookletUnsupported = totalSheetsEst > 64;
  const isBooklet =
    !hasCustom &&
    !bookletUnsupported &&
    totalSheetsEst > 1 &&
    imp.sheets_per_signature >= totalSheetsEst &&
    !imp.balance_signatures;
  const isStandard =
    !hasCustom && imp.sheets_per_signature === 4 && imp.balance_signatures && !isBooklet;
  const isPerfect = !hasCustom && imp.sheets_per_signature === 1 && !isBooklet;
  const activePreset: SigPresetId = isStandard
    ? 'standard'
    : isBooklet
      ? 'booklet'
      : isPerfect
        ? 'perfect'
        : 'custom';

  return (
    <div className={styles.bookOptLayout}>
      <div className={styles.bookOptControls}>
        {/* Section 1: Folding, Signatures & Page Range */}
        <div>
          <div className={styles.optSectionTitle}>Folding & Signatures</div>
          <div className={styles.formGrid}>
            <QSelect<ImpositionFormat>
              label={t('impose.format')}
              ariaLabel={t('impose.format')}
              title={t('impose.formatHint')}
              value={format}
              testId="impose-opt-format"
              options={[
                { value: 'folio', label: t('impose.formatFolio') },
                { value: 'quarto', label: t('impose.formatQuarto') },
                { value: 'octavo', label: t('impose.formatOctavo') },
              ]}
              onChange={(nextFormat) => onPatch({ format: nextFormat })}
            />

            <QSelect<SigPresetId>
              label={t('impose.sigPresets')}
              ariaLabel={t('impose.sigPresets')}
              title={
                bookletUnsupported
                  ? `${t('impose.sigPresetsHint')} Single Booklet requires ≤ 64 sheets (this book has ${totalSheetsEst} sheets).`
                  : t('impose.sigPresetsHint')
              }
              value={activePreset}
              testId="select-sig-preset"
              options={[
                { value: 'standard', label: `${t('impose.presetStandard')} (4-sheet balanced)` },
                {
                  value: 'booklet',
                  label: bookletUnsupported
                    ? `${t('impose.presetBooklet')} (> 64 sheet limit)`
                    : `${t('impose.presetBooklet')} (1 nested sig)`,
                  disabled: bookletUnsupported,
                },
                { value: 'perfect', label: `${t('impose.presetPerfect')} (1 sheet/sig)` },
                ...(activePreset === 'custom' ? [{ value: 'custom' as const, label: 'Custom' }] : []),
              ]}
              onChange={(preset) => {
                if (preset === 'standard') {
                  setCustomResetNonce((n) => n + 1);
                  onPatch({
                    custom_signatures: null,
                    sheets_per_signature: 4,
                    balance_signatures: true,
                    uniform_signatures: false,
                  });
                } else if (preset === 'booklet' && !bookletUnsupported) {
                  const all = Math.min(64, Math.max(1, totalSheetsEst));
                  setCustomResetNonce((n) => n + 1);
                  onPatch({
                    custom_signatures: null,
                    sheets_per_signature: all,
                    balance_signatures: false,
                    uniform_signatures: false,
                  });
                } else if (preset === 'perfect') {
                  setCustomResetNonce((n) => n + 1);
                  onPatch({
                    custom_signatures: null,
                    sheets_per_signature: 1,
                    balance_signatures: false,
                    uniform_signatures: false,
                  });
                }
              }}
            />

            <CustomSigsField
              key={`${imp.custom_signatures?.join(',') ?? ''}:${customResetNonce}:${resetNonce}`}
              savedValue={imp.custom_signatures}
              onPatch={onPatch}
            />

            <PageRangeField
              key={`${imp.page_range ?? ''}:${resetNonce}`}
              savedValue={imp.page_range}
              compiledTotalPages={compiledTotalPages}
              onPatch={onPatch}
            />

            <QSelect<PageDirection>
              label={t('impose.bindingDirection')}
              ariaLabel={t('impose.bindingDirection')}
              title={t('impose.bindingDirectionHint')}
              value={imp.page_direction ?? 'ltr'}
              testId="select-impose-page-direction"
              options={[
                { value: 'ltr', label: t('typeset.dirLtr') },
                { value: 'rtl', label: t('typeset.dirRtl') },
              ]}
              onChange={(page_direction) => onPatch({ page_direction })}
            />
          </div>
        </div>

        {planWarnings.length > 0 && (
          <div
            className={`${styles.banner} ${styles.bannerWarn}`}
            style={{ flexDirection: 'column', alignItems: 'flex-start', gap: 4 }}
            data-testid="impose-options-warnings"
          >
            {planWarnings.map((w, idx) => (
              <span key={idx} style={{ fontSize: 'var(--q-text-xs)' }}>
                {humanizeWarningText(w)}
              </span>
            ))}
          </div>
        )}

        {/* Section 2: Printer Mode, Scaling & Margins */}
        <div className={styles.bookOptSection}>
          <div className={styles.optSectionTitle}>Printer & Sheet Layout</div>
          <div className={styles.formGrid}>
            <QSelect<DuplexMode>
              label={t('impose.duplexMode')}
              ariaLabel={t('impose.duplexMode')}
              title={
                isPortrait
                  ? 'Portrait sheet: Long edge flips horizontally like a book'
                  : 'Landscape sheet: Short edge flips horizontally like a book'
              }
              value={duplexMode}
              testId="select-duplex-mode"
              options={[
                { value: 'duplex', label: t('impose.duplexAuto') },
                { value: 'manual_duplex', label: t('impose.duplexManual') },
                { value: 'fronts_only', label: t('impose.duplexFronts') },
                { value: 'backs_only', label: t('impose.duplexBacks') },
              ]}
              onChange={(duplex_mode) => onPatch({ duplex_mode })}
            />

            <QSelect<ScalingMode>
              label={t('impose.scalingMode')}
              ariaLabel={t('impose.scalingMode')}
              title={t('impose.scalingHint')}
              value={scalingMode}
              testId="select-scaling-mode"
              options={[
                { value: 'original', label: t('impose.scalingOriginal') },
                { value: 'fit', label: t('impose.scalingFit') },
              ]}
              onChange={(scaling_mode) => onPatch({ scaling_mode })}
            />

            <QSelect<PagePositioning>
              label={t('impose.pagePositioning')}
              ariaLabel={t('impose.pagePositioning')}
              title={t('impose.posHint')}
              value={positioning}
              testId="select-page-positioning"
              options={[
                { value: 'spine_aligned', label: t('impose.posSpine') },
                { value: 'centered', label: t('impose.posCentered') },
              ]}
              onChange={(page_positioning) => onPatch({ page_positioning })}
            />

            <QNumberInput
              label={t('impose.sheetMargin')}
              ariaLabel={t('impose.sheetMargin')}
              title={t('impose.sheetMarginHint')}
              value={imp.sheet_margin_mm ?? 0}
              min={0}
              max={40}
              step={0.5}
              unit="mm"
              testId="input-sheet-margin"
              onChange={(sheet_margin_mm) => onPatch({ sheet_margin_mm })}
            />
          </div>

          {(duplexMode === 'manual_duplex' || duplexMode === 'backs_only') && (
            <div className={styles.ribbonRow}>
              <QSwitch
                label={t('impose.reverseManualBacks')}
                title="Reverse back-side sheet order when manually feeding the printed stack back into your printer"
                checked={imp.reverse_manual_backs ?? true}
                testId="switch-reverse-manual-backs"
                onChange={(reverse_manual_backs) => onPatch({ reverse_manual_backs })}
              />
            </div>
          )}
        </div>

        {/* Section 3: Mark Appearance, Sewing Marks & Spine Bounds */}
        <div className={styles.bookOptSection}>
          <div className={styles.optSectionTitle}>Bindery & Sewing Marks</div>
          <div className={styles.formGrid}>
            <QSelect<MarkTone>
              label={t('impose.markTone')}
              ariaLabel={t('impose.markTone')}
              title={t('impose.markAppearanceHint')}
              value={imp.mark_tone ?? 'black'}
              testId="select-mark-tone"
              options={[
                { value: 'black', label: t('impose.markToneBlack') },
                { value: 'dark_gray', label: t('impose.markToneDarkGray') },
                { value: 'light_gray', label: t('impose.markToneLightGray') },
              ]}
              onChange={(mark_tone) => onPatch({ mark_tone })}
            />

            <QSelect<MarkLineStyle>
              label={t('impose.markLineStyle')}
              ariaLabel={t('impose.markLineStyle')}
              title={t('impose.markAppearanceHint')}
              value={imp.mark_line_style ?? 'solid'}
              testId="select-mark-line-style"
              options={[
                { value: 'solid', label: t('impose.markLineSolid') },
                { value: 'dashed', label: t('impose.markLineDashed') },
                { value: 'dotted', label: t('impose.markLineDotted') },
              ]}
              onChange={(mark_line_style) => onPatch({ mark_line_style })}
            />

            <QSelect<SewingMarksMode>
              label={t('impose.sewingMarks')}
              ariaLabel={t('impose.sewingMarks')}
              title={t('impose.sewingHint')}
              value={sewing.mode}
              testId="select-sewing-mode"
              options={[
                { value: 'none', label: t('impose.sewingNone') },
                { value: 'spine_outside', label: t('impose.sewingOutside') },
                { value: 'signature_center', label: t('impose.sewingCenter') },
                { value: 'all_folios', label: t('impose.sewingAll') },
              ]}
              onChange={(mode) => onPatch({ sewing_marks: { mode } })}
            />

            <div className={styles.optField} data-q-tip={t('impose.spineBoundsHint')}>
              <label className={styles.optLabel}>{t('impose.spineBounds')}</label>
              <div style={{ paddingBlockStart: 5 }}>
                <QSwitch
                  label={t('impose.spineBoundsLabel')}
                  title={t('impose.spineBoundsHint')}
                  checked={imp.spine_bounds_marks ?? false}
                  testId="switch-spine-bounds"
                  onChange={(spine_bounds_marks) => onPatch({ spine_bounds_marks })}
                />
              </div>
            </div>
          </div>

          {sewing.mode !== 'none' && (
            <div className={styles.formGrid}>
              <QNumberInput
                label={t('impose.sewingStations')}
                ariaLabel={t('impose.sewingStations')}
                title="Total piercing holes along the spine including top and bottom kettle stitches"
                value={sewing.stations}
                min={2}
                max={12}
                step={1}
                testId="input-sewing-stations"
                onChange={(stations) => onPatch({ sewing_marks: { stations } })}
              />
              <QNumberInput
                label={t('impose.sewingMargin')}
                ariaLabel={t('impose.sewingMargin')}
                title="Distance from head and tail edges to the outer kettle stitch holes"
                value={sewing.margin_mm}
                min={2}
                max={60}
                step={1}
                unit="mm"
                testId="input-sewing-margin"
                onChange={(margin_mm) => onPatch({ sewing_marks: { margin_mm } })}
              />
              <QNumberInput
                label={t('impose.sewingTape')}
                ariaLabel={t('impose.sewingTape')}
                title="Paired piercing mark width for sewing over linen tapes (0 mm for single cord/kettle holes)"
                value={sewing.tape_width_mm}
                min={0}
                max={25}
                step={0.5}
                unit="mm"
                testId="input-sewing-tape"
                onChange={(tape_width_mm) => onPatch({ sewing_marks: { tape_width_mm } })}
              />
              <QSelect<SewingMarkStyle>
                label={t('impose.sewingStyle')}
                ariaLabel={t('impose.sewingStyle')}
                title="Visual style of piercing guides printed along the fold"
                value={sewing.style ?? 'crosshair'}
                testId="select-sewing-style"
                options={[
                  { value: 'crosshair', label: t('impose.sewingStyleCrosshair') },
                  { value: 'tick', label: t('impose.sewingStyleTick') },
                  { value: 'micro_dot', label: t('impose.sewingStyleMicroDot') },
                ]}
                onChange={(style) => onPatch({ sewing_marks: { style } })}
              />
            </div>
          )}
        </div>
      </div>

      <ImpositionSchematic imp={imp} totalSheetsEst={totalSheetsEst} />
    </div>
  );
}

export function ImpositionTab() {
  const { t } = useI18n();
  const {
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    compileState,
    imposedOutput,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
  } = useStudio();
  const [customSheetForced, setCustomSheetForced] = useState(false);
  const [imposeResetNonce, setImposeResetNonce] = useState(0);
  const pendingDimsRef = useRef<{ w: number; h: number } | null>(null);
  const rotateGenRef = useRef(0);

  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  const working = compileState === 'imposing' || compileState === 'compiling';

  const matchedSheet =
    SHEET_PRESETS.find(
      (p) =>
        imp &&
        Math.abs(p.w - imp.sheet_width_mm) < 0.5 &&
        Math.abs(p.h - imp.sheet_height_mm) < 0.5,
    )?.id ?? 'custom';
  const currentSheet = customSheetForced ? 'custom' : matchedSheet;

  const activeEst = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const totalSheetsEst =
    imposedOutput?.plan?.total_sheets ??
    diagnostics?.signature_plan.total_sheets ??
    activeEst?.estimated_signature_plan.total_sheets ??
    4;

  const advancedCount = imp
    ? Number((imp.sewing_marks?.mode ?? 'none') !== 'none') +
      Number((imp.duplex_mode ?? 'duplex') !== 'duplex') +
      Number((imp.scaling_mode ?? 'original') !== 'original') +
      Number((imp.page_positioning ?? 'spine_aligned') !== 'spine_aligned') +
      Number((imp.sheet_margin_mm ?? 0) > 0) +
      Number(Boolean(imp.spine_bounds_marks)) +
      Number((imp.mark_tone ?? 'black') !== 'black') +
      Number((imp.mark_line_style ?? 'solid') !== 'solid') +
      Number(Boolean(imp.custom_signatures && imp.custom_signatures.length > 0)) +
      Number(Boolean(imp.page_range))
    : 0;

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.impose')} testId="ribbon-panel-impose">
        <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QSelect
                compact
                ariaLabel={t('impose.sheetPreset')}
                title={t('tip.sheetPreset')}
                value={currentSheet}
                disabled={disabled}
                testId="select-sheet-preset"
                minWidth={130}
                options={[
                  ...SHEET_PRESETS.map((p) => ({ value: p.id, label: p.label })),
                  { value: 'custom', label: 'Custom mm' },
                ]}
                onChange={(id) => {
                  pendingDimsRef.current = null;
                  if (id === 'custom') {
                    setCustomSheetForced(true);
                    return;
                  }
                  setCustomSheetForced(false);
                  const p = SHEET_PRESETS.find((x) => x.id === id);
                  if (p) {
                    void updateImposition({ sheet_width_mm: p.w, sheet_height_mm: p.h });
                  }
                }}
              />
              <QButton
                variant="ghost"
                size="xs"
                icon={<RefreshCw size={13} />}
                ariaLabel={t('impose.rotateSheet')}
                title={t('tip.rotateSheet')}
                disabled={disabled}
                testId="btn-rotate-sheet"
                onClick={() => {
                  if (!imp) return;
                  const cur = pendingDimsRef.current ?? {
                    w: imp.sheet_width_mm,
                    h: imp.sheet_height_mm,
                  };
                  const next = { w: cur.h, h: cur.w };
                  pendingDimsRef.current = next;
                  const gen = ++rotateGenRef.current;
                  void updateImposition({
                    sheet_width_mm: next.w,
                    sheet_height_mm: next.h,
                  }).finally(() => {
                    if (rotateGenRef.current === gen) {
                      pendingDimsRef.current = null;
                    }
                  });
                }}
              />
              {currentSheet === 'custom' && (
                <>
                  <QNumberInput
                    ariaLabel={t('impose.sheetWidth')}
                    title="Printer sheet width in mm"
                    value={imp?.sheet_width_mm ?? 297}
                    min={100}
                    max={1000}
                    step={1}
                    unit="W"
                    width={40}
                    disabled={disabled}
                    testId="input-sheet-width"
                    onChange={(sheet_width_mm) => {
                      pendingDimsRef.current = null;
                      void updateImposition({ sheet_width_mm });
                    }}
                  />
                  <QNumberInput
                    ariaLabel={t('impose.sheetHeight')}
                    title="Printer sheet height in mm"
                    value={imp?.sheet_height_mm ?? 210}
                    min={100}
                    max={1000}
                    step={1}
                    unit="H"
                    width={40}
                    disabled={disabled}
                    testId="input-sheet-height"
                    onChange={(sheet_height_mm) => {
                      pendingDimsRef.current = null;
                      void updateImposition({ sheet_height_mm });
                    }}
                  />
                </>
              )}
            </div>
            <div className={styles.ribbonRow}>
              <QSelect<ImpositionFormat>
                compact
                ariaLabel={t('impose.format')}
                title={t('tip.imposeFormat')}
                value={imp?.format ?? 'folio'}
                disabled={disabled}
                testId="select-impose-format"
                minWidth={90}
                options={[
                  { value: 'folio', label: t('impose.formatFolioShort') },
                  { value: 'quarto', label: t('impose.formatQuartoShort') },
                  { value: 'octavo', label: t('impose.formatOctavoShort') },
                ]}
                onChange={(format) => void updateImposition({ format })}
              />
              <QNumberInput
                ariaLabel={t('impose.sheetsPerSig')}
                title={t('tip.sheetsPerSig')}
                value={imp?.sheets_per_signature ?? 4}
                min={1}
                max={64}
                step={1}
                unit="sh"
                width={34}
                disabled={disabled || Boolean(imp?.custom_signatures?.length)}
                testId="input-sheets-per-sig"
                onChange={(sheets_per_signature) => void updateImposition({ sheets_per_signature })}
              />
              <QSwitch
                label={t('impose.balanceSigs')}
                title={t('tip.balanceSigs')}
                checked={imp?.balance_signatures ?? true}
                disabled={
                  disabled ||
                  Boolean(imp?.custom_signatures?.length) ||
                  Boolean(imp?.uniform_signatures)
                }
                testId="switch-balance-sigs"
                onChange={(balance_signatures) => void updateImposition({ balance_signatures })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.blanks')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect<BlankPlacement>
              compact
              ariaLabel="Impose blank pages"
              title={t('tip.blankPlacement')}
              value={imp?.blank_placement ?? 'all_at_back'}
              disabled={disabled}
              testId="select-blank-placement"
              minWidth={108}
              options={[
                { value: 'all_at_back', label: t('impose.blanksBack') },
                { value: 'more_in_back', label: t('impose.blanksMoreBack') },
                { value: 'split', label: t('impose.blanksSplit') },
                { value: 'more_in_front', label: t('impose.blanksMoreFront') },
                { value: 'all_at_front', label: t('impose.blanksFront') },
              ]}
              onChange={(blank_placement) => void updateImposition({ blank_placement })}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('impose.frontFlyleaves')}
                title={t('tip.frontFlyleaves')}
                value={imp?.front_flyleaves ?? 0}
                min={0}
                max={8}
                step={1}
                unit="front"
                width={34}
                disabled={disabled}
                testId="input-front-flyleaves"
                onChange={(front_flyleaves) => void updateImposition({ front_flyleaves })}
              />
              <QNumberInput
                ariaLabel={t('impose.backFlyleaves')}
                title={t('tip.backFlyleaves')}
                value={imp?.back_flyleaves ?? 0}
                min={0}
                max={8}
                step={1}
                unit="back"
                width={34}
                disabled={disabled}
                testId="input-back-flyleaves"
                onChange={(back_flyleaves) => void updateImposition({ back_flyleaves })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.duplex')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QSelect<FlipEdge>
                compact
                ariaLabel={t('impose.flipEdge')}
                title={t('tip.flipEdge')}
                value={imp?.flip_edge ?? 'short_edge'}
                disabled={disabled}
                testId="select-flip-edge"
                minWidth={86}
                options={[
                  { value: 'short_edge', label: t('impose.flipShort') },
                  { value: 'long_edge', label: t('impose.flipLong') },
                ]}
                onChange={(flip_edge) => void updateImposition({ flip_edge })}
              />
              <QNumberInput
                ariaLabel={t('impose.creep')}
                title={t('tip.creep')}
                value={imp?.creep_mm ?? 0}
                min={0}
                max={15}
                step={0.1}
                unit="creep"
                width={36}
                disabled={disabled}
                testId="input-creep-mm"
                onChange={(creep_mm) => void updateImposition({ creep_mm })}
              />
            </div>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('impose.offsetX')}
                title={t('tip.offsetX')}
                value={imp?.back_offset_x_mm ?? 0}
                min={-25}
                max={25}
                step={0.25}
                unit="ΔX"
                width={34}
                disabled={disabled}
                testId="input-offset-x"
                onChange={(back_offset_x_mm) => void updateImposition({ back_offset_x_mm })}
              />
              <QNumberInput
                ariaLabel={t('impose.offsetY')}
                title={t('tip.offsetY')}
                value={imp?.back_offset_y_mm ?? 0}
                min={-25}
                max={25}
                step={0.25}
                unit="ΔY"
                width={34}
                disabled={disabled}
                testId="input-offset-y"
                onChange={(back_offset_y_mm) => void updateImposition({ back_offset_y_mm })}
              />
              <QNumberInput
                ariaLabel={t('impose.caliper')}
                title={t('tip.caliper')}
                value={volumeSettings?.paper_caliper_mm ?? 0.105}
                min={0.04}
                max={0.4}
                step={0.005}
                unit="mm"
                width={46}
                disabled={disabled}
                testId="input-caliper"
                onChange={(paper_caliper_mm) => void updateImposition({ paper_caliper_mm })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.marks')} disabled={disabled}>
          <div className={styles.ribbonStack}>
            <QSwitch
              label={t('impose.foldMarks')}
              title={t('tip.foldMarks')}
              checked={imp?.fold_marks ?? false}
              disabled={disabled}
              testId="switch-fold-marks"
              onChange={(fold_marks) => void updateImposition({ fold_marks })}
            />
            <QSwitch
              label={t('impose.trimMarks')}
              title={t('tip.trimMarks')}
              checked={imp?.trim_marks ?? false}
              disabled={disabled}
              testId="switch-trim-marks"
              onChange={(trim_marks) => void updateImposition({ trim_marks })}
            />
            <QSwitch
              label={t('impose.collationMarks')}
              title={t('tip.collationMarks')}
              checked={imp?.collation_marks ?? true}
              disabled={disabled}
              testId="switch-collation-marks"
              onChange={(collation_marks) => void updateImposition({ collation_marks })}
            />
          </div>
          <QButton
            variant="ribbon"
            icon={<SlidersHorizontal size={16} />}
            title={t('tip.imposeOptions')}
            disabled={disabled}
            testId="ribbon-impose-options"
            onClick={() => setImposeOptionsOpen(true)}
          >
            {advancedCount > 0 ? `${t('impose.options')} (${advancedCount})` : t('impose.options')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.output')} pinned>
          <QButton
            variant="ribbon"
            icon={<Ruler size={17} />}
            title={t('tip.calibrationSheet')}
            testId="ribbon-calibration-btn"
            onClick={downloadCalibrationSheet}
          >
            {t('impose.calibrationSheet')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Layers size={17} />}
            title={t('tip.imposeView')}
            disabled={disabled || working}
            testId="ribbon-impose-view"
            onClick={() => void imposeActiveVolume(false)}
          >
            {t('impose.imposeAndView')}
          </QButton>
          <QButton
            variant={imposedOutput ? 'ribbonPrimary' : 'ribbon'}
            icon={<Download size={17} />}
            title={t('tip.imposeDownload')}
            disabled={disabled || working}
            testId="ribbon-impose-download"
            onClick={() => requestExportPdf('imposed')}
          >
            {t('impose.downloadImposed')}
          </QButton>
        </QToolbarGroup>
      </QToolbar>

      {imp && (
        <QDialog
          open={imposeOptionsOpen}
          onOpenChange={setImposeOptionsOpen}
          title={t('impose.optionsTitle')}
          size="xl"
          testId="impose-options-dialog"
          footer={
            <div className={styles.dialogFooterSpread}>
              <QButton
                variant="ghost"
                size="sm"
                icon={<RotateCcw size={13} />}
                testId="impose-options-reset"
                onClick={() => {
                  setImposeResetNonce((n) => n + 1);
                  void updateImposition({
                    format: 'folio',
                    sheets_per_signature: 4,
                    balance_signatures: true,
                    uniform_signatures: false,
                    custom_signatures: null,
                    page_range: null,
                    page_direction: 'ltr',
                    duplex_mode: 'duplex',
                    reverse_manual_backs: true,
                    scaling_mode: 'original',
                    page_positioning: 'spine_aligned',
                    sheet_margin_mm: 0,
                    fold_marks: false,
                    trim_marks: false,
                    collation_marks: true,
                    spine_bounds_marks: false,
                    mark_tone: 'black',
                    mark_line_style: 'solid',
                    sewing_marks: {
                      mode: 'none',
                      stations: 5,
                      margin_mm: 15,
                      tape_width_mm: 0,
                      style: 'crosshair',
                    },
                  });
                }}
              >
                {t('impose.resetDefaults')}
              </QButton>
              <QButton variant="primary" size="sm" onClick={() => setImposeOptionsOpen(false)}>
                {t('common.close')}
              </QButton>
            </div>
          }
        >
          <ImposeOptionsBody
            key={activeVolumeId}
            imp={imp}
            totalSheetsEst={totalSheetsEst}
            compiledTotalPages={diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? null}
            planWarnings={volumeSettings?.warnings ?? []}
            resetNonce={imposeResetNonce}
            onPatch={(patch) => void updateImposition(patch)}
          />
        </QDialog>
      )}
    </>
  );
}
