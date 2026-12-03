import { ChevronDown, ChevronUp } from '@/ui/icons';
import { useId, useState } from 'react';
import type {
  FeedToken,
  ImpositionFormat,
  ImpositionPreviewResult,
  ImpositionSpec,
  ImpositionSummary,
  MarkBox,
  MarkLine,
  MarkLineStyle,
  MarkTone,
  SheetGeometry,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { matchesMedia, QButton, QSegmentedControl, QSwitch, useMediaQuery } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './OptionsDialog.module.css';
import { SignatureDiagram3D } from './SignatureDiagram3D';

export type ImposePreviewTab = 'signatures' | 'sheet' | 'duplex';
export type ImposePreviewSide = 'front' | 'back';
export type ImposePreviewSheet = 'outer' | 'inner';

/* Paper stays cream in both themes, so anything drawn ON paper uses the shared --q-paper-* tokens. */
const PAPER = 'var(--q-bg-paper)';
const PAPER_RULE = 'var(--q-paper-border)';
const PAGE_FILL = 'var(--q-paper-tint)';
const PAGE_RULE = 'var(--q-paper-rule)';
const PAGE_INK = 'var(--q-paper-ink)';
const PAGE_INK_2 = 'var(--q-paper-ink-muted)';
const BENCH_INK = 'var(--q-ink-primary)';
const BENCH_INK_2 = 'var(--q-ink-secondary)';
const BENCH_INK_3 = 'var(--q-ink-muted)';
const BENCH_ACCENT = 'var(--q-accent)';

function markInk(tone: MarkTone): string {
  const gray = tone === 'light_gray' ? 0.62 : tone === 'dark_gray' ? 0.35 : 0;
  const v = Math.round(gray * 255);
  return `rgb(${v}, ${v}, ${v})`;
}

function markDash(style: MarkLineStyle): string | undefined {
  return style === 'dashed' ? '3.1 2.5' : style === 'dotted' ? '1 2.1' : undefined;
}

const FORMAT_LABEL_KEY = {
  folio: 'impose.preview.formatFolio',
  quarto: 'impose.preview.formatQuarto',
  octavo: 'impose.preview.formatOctavo',
  sextodecimo: 'impose.preview.formatSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

export interface ImposePreviewProps {
  imp: ImpositionSpec;
  preview: ImpositionPreviewResult | null;
  previewError?: string | null;
  previewFresh?: boolean;
  summary: ImpositionSummary | null;
  tab: ImposePreviewTab;
  onTabChange: (tab: ImposePreviewTab) => void;
  side: ImposePreviewSide;
  onSideChange: (side: ImposePreviewSide) => void;
  sheetPick: ImposePreviewSheet;
  onSheetPickChange: (sheet: ImposePreviewSheet) => void;
  /** Sheets per signature, as the engine plans them for the current settings. */
  sheetsPerSig: number[];
  caliperMm: number;
  showGuides: boolean;
  onShowGuidesChange: (show: boolean) => void;
}

export function ImposePreview(props: ImposePreviewProps) {
  const { t, tp } = useI18n();
  const { imp, preview, summary, tab, onTabChange, side, sheetPick, sheetsPerSig } = props;
  const format = imp.format ?? 'folio';
  const numSigs = Math.max(1, sheetsPerSig.length);
  const firstSigSheets = Math.max(1, sheetsPerSig[0] ?? imp.sheets_per_signature);
  const maxSheets = Math.max(1, ...sheetsPerSig);
  const totalSheets = sheetsPerSig.reduce((a, b) => a + b, 0) || firstSigSheets;
  const pickInner = sheetPick === 'inner' && firstSigSheets > 1;
  const sheetInSig = pickInner ? firstSigSheets - 1 : 0;
  const isPortrait = imp.sheet_height_mm > imp.sheet_width_mm;

  const model = preview?.sheet ?? null;
  const effectiveSummary = preview?.summary ?? summary;
  const formatLabel = t(FORMAT_LABEL_KEY[format]);

  const sewing = imp.sewing_marks;
  const sewingOn = Boolean(sewing && sewing.mode !== 'none');
  const gatheringMode = imp.custom_signatures?.length
    ? 'custom'
    : imp.uniform_signatures
      ? 'uniform'
      : (imp.balance_signatures ?? true)
        ? 'balanced'
        : 'fixed';

  const narrowPreview = useMediaQuery('(max-width: 900px)');
  const [collapsed, setCollapsed] = useState(() => matchesMedia('(max-height: 500px)'));
  const isCollapsed = narrowPreview && collapsed;

  return (
    <div
      className={styles.bookOptPreviewPane}
      data-testid="impose-options-preview"
      data-collapsed={isCollapsed ? 'true' : undefined}
      data-agent-watch=""
    >
      <div className={styles.bookOptPreviewHeader}>
        {narrowPreview && (
          <span className={styles.bookOptPreviewTitle}>
            <span className={styles.bookOptPreviewLabel}>{t('bookOpt.livePreview')}</span>
          </span>
        )}
        <QSegmentedControl<ImposePreviewTab>
          ariaLabel={t('impose.preview.tabsLabel')}
          value={tab}
          testId="impose-preview-mode"
          onChange={onTabChange}
          options={[
            { value: 'signatures', label: t('impose.preview.tabSignatures'), testId: 'impose-preview-folding' },
            { value: 'sheet', label: t('impose.preview.tabSheet'), testId: 'impose-preview-sheet' },
            { value: 'duplex', label: t('impose.preview.tabDuplex'), testId: 'impose-preview-duplex' },
          ]}
        />
        {tab !== 'signatures' && !isCollapsed && (
          <QSwitch
            label={t('impose.preview.guides')}
            title={t('impose.preview.guidesHint')}
            checked={props.showGuides}
            testId="toggle-print-guides-dialog"
            onChange={props.onShowGuidesChange}
          />
        )}
        {narrowPreview && (
          <QButton
            variant="ghost"
            size="xs"
            icon={isCollapsed ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
            ariaLabel={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
            title={isCollapsed ? t('bookOpt.showPreview') : t('bookOpt.hidePreview')}
            pressed={!isCollapsed}
            testId="btn-toggle-options-preview"
            className={styles.bookOptPreviewToggle}
            onClick={() => setCollapsed((v) => !v)}
          />
        )}
      </div>

      {tab === 'sheet' && (
        <div className={styles.bookOptPreviewSubbar}>
          <QSegmentedControl<ImposePreviewSide>
            ariaLabel={t('impose.preview.sideLabel')}
            value={side}
            testId="impose-preview-side"
            onChange={props.onSideChange}
            options={[
              { value: 'front', label: t('impose.preview.front'), testId: 'impose-preview-front' },
              { value: 'back', label: t('impose.preview.back'), testId: 'impose-preview-back' },
            ]}
          />
          {firstSigSheets > 1 && (
            <QSegmentedControl<ImposePreviewSheet>
              ariaLabel={t('impose.preview.sheetLabel')}
              value={sheetPick}
              testId="impose-preview-sheet-pick"
              onChange={props.onSheetPickChange}
              options={[
                { value: 'outer', label: t('impose.preview.outerSheet'), testId: 'impose-preview-sheet-outer' },
                { value: 'inner', label: t('impose.preview.innerSheet'), testId: 'impose-preview-sheet-inner' },
              ]}
            />
          )}
        </div>
      )}

      <div
        className={styles.bookOptPreviewStage}
        style={tab !== 'signatures' && props.previewFresh === false ? { opacity: 0.65 } : undefined}
      >
        {props.previewError && !model && tab !== 'signatures' ? (
          <div
            className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
            role="alert"
            data-testid="impose-preview-error"
          >
            {props.previewError}
          </div>
        ) : (
          <>
            {tab === 'sheet' && (
              <SheetFace
                imp={imp}
                model={model}
                showGuides={props.showGuides}
                ariaLabel={t('impose.preview.sheetAria', {
                  format: formatLabel,
                  side: side === 'back' ? t('impose.preview.back') : t('impose.preview.front'),
                })}
              />
            )}
            {tab === 'duplex' && (
              <DuplexCreepFigure
                imp={imp}
                registrationFront={preview?.registration_front ?? null}
                feedTokens={preview?.feed_order ?? []}
                backNeeds180={effectiveSummary?.back_needs_180 ?? false}
                spineFoldLayers={effectiveSummary?.spine_fold_layers ?? 1}
                maxSheets={maxSheets}
                caliperMm={props.caliperMm}
                suggestedCreepMm={effectiveSummary?.suggested_creep_mm ?? null}
                showGuides={props.showGuides}
              />
            )}
          </>
        )}
        {tab === 'signatures' && (
          <SignatureDiagram3D
            sigCount={numSigs}
            sheetsPerSig={imp.sheets_per_signature}
            sheetsPerSigList={sheetsPerSig}
            totalSheets={totalSheets}
            format={format}
            pagesPerSheet={effectiveSummary?.pages_per_sheet ?? 4}
            spineFoldLayers={effectiveSummary?.spine_fold_layers ?? 1}
            maxSewingStations={effectiveSummary?.max_sewing_stations ?? 12}
            gatheringMode={gatheringMode}
            sewingEnabled={sewingOn}
            sewingStations={sewing?.stations}
            collationMarks={imp.collation_marks}
            creepMm={imp.creep_mm}
            className={styles.bookOptSvgPlain}
          />
        )}
      </div>

      {tab === 'sheet' && (
        <div
          className={styles.bookOptCaption}
          data-testid="impose-preview-caption"
          data-q-tip={
            side === 'back' && (model?.rotate_180 ?? effectiveSummary?.back_needs_180)
              ? `${t('impose.preview.sheetCaptionTip')} ${t('impose.preview.flipRotatedLine')}`
              : t('impose.preview.sheetCaptionTip')
          }
        >
          {t('impose.preview.sheetCaption', {
            w: imp.sheet_width_mm.toFixed(0),
            h: imp.sheet_height_mm.toFixed(0),
            orientation: isPortrait ? t('impose.preview.portrait') : t('impose.preview.landscape'),
            sheet: sheetInSig + 1,
            sheets: firstSigSheets,
          })}
        </div>
      )}

      <div className={studioStyles.bookOptChips} data-q-preview-chips="">
        <span className={styles.bookOptChip}>{formatLabel}</span>
        <span className={styles.bookOptChip}>
          {imp.page_direction === 'rtl' ? t('impose.preview.rtl') : t('impose.preview.ltr')}
        </span>
        <span className={styles.bookOptChip}>
          {tp('impose.preview.sigChip', numSigs, { sheets: tp('impose.preview.sheetCount', totalSheets) })}
        </span>
        {imp.custom_signatures && imp.custom_signatures.length > 0 && (
          <span className={styles.bookOptChip}>
            {t('impose.preview.customChip', { list: imp.custom_signatures.join(', ') })}
          </span>
        )}
        {imp.page_range && (
          <span className={styles.bookOptChip}>{t('impose.preview.rangeChip', { range: imp.page_range })}</span>
        )}
      </div>
    </div>
  );
}

/* ─────────────────────────────── Front / Back ─────────────────────────────── */

const SHEET_VIEW_W = 378;
const SHEET_VIEW_H = 256;

function SheetFace({
  imp,
  model,
  showGuides,
  ariaLabel,
}: {
  imp: ImpositionSpec;
  model: SheetGeometry | null;
  showGuides: boolean;
  ariaLabel: string;
}) {
  const clipId = `${useId().replace(/[^a-zA-Z0-9_-]/g, '')}-sheet`;
  if (!model) {
    return (
      <svg
        viewBox={`0 0 ${SHEET_VIEW_W} ${SHEET_VIEW_H}`}
        className={styles.bookOptSvgPlain}
        role="img"
        aria-label={ariaLabel}
      />
    );
  }
  const W = model.sheet_w;
  const H = model.sheet_h;
  const s = Math.min(340 / W, 232 / H);
  const ox = (SHEET_VIEW_W - W * s) / 2;
  const oy = (SHEET_VIEW_H - H * s) / 2;

  // Sheet (paper) coordinates → SVG.
  const px = (x: number) => ox + x * s;
  const py = (y: number) => oy + (H - y) * s;
  // Printed content passes through the side's PDF transform first (180° turn and back offset).
  const cx = (x: number) => (model.rotate_180 ? W - model.off_x - x : x + model.off_x);
  const cy = (y: number) => (model.rotate_180 ? H - model.off_y - y : y + model.off_y);
  const box = (b: MarkBox) => {
    const xa = px(cx(b.x));
    const xb = px(cx(b.x + b.w));
    const ya = py(cy(b.y));
    const yb = py(cy(b.y + b.h));
    return { x: Math.min(xa, xb), y: Math.min(ya, yb), w: Math.abs(xb - xa), h: Math.abs(yb - ya) };
  };

  const ink = markInk(imp.mark_tone ?? 'black');
  const dash = markDash(imp.mark_line_style ?? 'solid');
  const strokeOf = (l: MarkLine) => Math.max(0.9, l.width_pt * 3);
  const lines = (list: MarkLine[]) =>
    list.map((l, i) => (
      <line
        key={i}
        x1={px(cx(l.x1))}
        y1={py(cy(l.y1))}
        x2={px(cx(l.x2))}
        y2={py(cy(l.y2))}
        stroke={ink}
        strokeWidth={strokeOf(l)}
        strokeDasharray={l.styled ? dash : undefined}
      />
    ));
  // Dots stay true to position; size is lifted to a visible minimum.
  const dots = (list: MarkBox[], min: number) =>
    list.map((d, i) => {
      const r = box(d);
      const w = Math.max(min, r.w);
      const h = Math.max(min, r.h);
      return <rect key={i} x={r.x + r.w / 2 - w / 2} y={r.y + r.h / 2 - h / 2} width={w} height={h} fill={ink} />;
    });

  const { marks } = model;
  const labelSize = model.rows >= 4 ? 9.5 : model.cols >= 4 ? 11 : 14;
  const horizontalFolds = model.horizontal_folds;

  return (
    <svg
      viewBox={`0 0 ${SHEET_VIEW_W} ${SHEET_VIEW_H}`}
      className={styles.bookOptSvgPlain}
      role="img"
      aria-label={ariaLabel}
    >
      <defs>
        <clipPath id={clipId}>
          <rect x={px(0)} y={py(H)} width={W * s} height={H * s} />
        </clipPath>
      </defs>
      <rect x={px(0)} y={py(H)} width={W * s} height={H * s} rx={2} fill={PAPER} stroke={PAPER_RULE} strokeWidth={1.1} />

      <g clipPath={`url(#${clipId})`}>
        {model.cells.map((c) => {
          if (c.w <= 0 || c.h <= 0) return null;
          const r = box(c);
          const mx = r.x + r.w / 2;
          const my = r.y + r.h / 2;
          // The page's own frame: a quarter turn swaps its width and height on the sheet.
          const pw = c.quarter_turn === 0 ? r.w : r.h;
          const ph = c.quarter_turn === 0 ? r.h : r.w;
          // SVG y runs down, so a positive angle turns clockwise as seen on the sheet.
          const angle = (c.quarter_turn * 90 + (c.rotate_180 !== model.rotate_180 ? 180 : 0) + 360) % 360;
          return (
            <g key={`${c.col}-${c.row}`}>
              <rect x={r.x} y={r.y} width={r.w} height={r.h} fill={PAGE_FILL} stroke={PAGE_RULE} strokeWidth={0.8} />
              <g transform={angle ? `rotate(${angle} ${mx} ${my})` : undefined} data-turn={angle}>
                {/* Head rule: shows which way up the page is printed. */}
                <line
                  x1={mx - pw * 0.22}
                  y1={my - ph * 0.3}
                  x2={mx + pw * 0.22}
                  y2={my - ph * 0.3}
                  stroke={PAGE_INK_2}
                  strokeWidth={1.1}
                />
                <text
                  x={mx}
                  y={my}
                  textAnchor="middle"
                  dominantBaseline="central"
                  fontSize={labelSize}
                  fontWeight={700}
                  fill={PAGE_INK}
                  fontFamily="var(--q-font-ui), system-ui, sans-serif"
                  style={{ fontVariantNumeric: 'lining-nums tabular-nums' }}
                >
                  {c.label}
                </text>
                {angle !== 0 && (
                  // Baseline rule, the printer's convention: a turned 6 must not read as 9.
                  <line
                    x1={mx - String(c.label).length * labelSize * 0.3}
                    y1={my + labelSize * 0.62}
                    x2={mx + String(c.label).length * labelSize * 0.3}
                    y2={my + labelSize * 0.62}
                    stroke={PAGE_INK}
                    strokeWidth={1.2}
                    data-testid="impose-preview-turned-baseline"
                  />
                )}
              </g>
            </g>
          );
        })}

        {(marks.fold.length > 0 || marks.spine_bounds.length > 0) && (
          <g data-testid="schematic-printed-fold-marks">
            {lines(marks.fold)}
            {lines(marks.spine_bounds)}
          </g>
        )}
        {marks.trim.length > 0 && <g data-testid="schematic-trim-marks">{lines(marks.trim)}</g>}
        {marks.collation.length > 0 && (
          <g data-testid="schematic-collation-mark">
            {marks.collation.map((b, i) => {
              const r = box(b);
              return <rect key={i} x={r.x} y={r.y} width={Math.max(1.4, r.w)} height={Math.max(1.2, r.h)} fill={ink} />;
            })}
          </g>
        )}
        {(marks.sewing_lines.length > 0 || marks.sewing_dots.length > 0) && (
          <g data-testid="schematic-sewing-marks">
            {lines(marks.sewing_lines)}
            {dots(marks.sewing_dots, 2)}
          </g>
        )}
      </g>

      {/* Non-printing guides: where the paper folds and the printer's safe margin. */}
      {showGuides && (
        <g data-testid="schematic-guides" aria-hidden="true">
          {model.margin > 0 && (
            <rect
              className={studioStyles.npGuide}
              x={px(model.margin)}
              y={py(H - model.margin)}
              width={(W - 2 * model.margin) * s}
              height={(H - 2 * model.margin) * s}
            />
          )}
          {model.vertical_folds.map((fx) => (
            <line key={fx} className={studioStyles.npGuide} x1={px(fx)} y1={py(H) - 6} x2={px(fx)} y2={py(0) + 6} />
          ))}
          {horizontalFolds.map((fy) => (
            <line key={fy} className={studioStyles.npGuide} x1={px(0) - 6} y1={py(fy)} x2={px(W) + 6} y2={py(fy)} />
          ))}
        </g>
      )}
    </svg>
  );
}

/* ─────────────────────────────── Duplex & Creep ─────────────────────────────── */

const DUPLEX_VIEW_W = 378;
const DUPLEX_VIEW_H = 314;

function DuplexCreepFigure({
  imp,
  registrationFront,
  feedTokens,
  backNeeds180,
  spineFoldLayers,
  maxSheets,
  caliperMm,
  suggestedCreepMm,
  showGuides,
}: {
  imp: ImpositionSpec;
  registrationFront: SheetGeometry | null;
  feedTokens: FeedToken[];
  backNeeds180: boolean;
  spineFoldLayers: number;
  maxSheets: number;
  caliperMm: number;
  suggestedCreepMm: number | null;
  showGuides: boolean;
}) {
  const { t } = useI18n();
  return (
    <svg
      viewBox={`0 0 ${DUPLEX_VIEW_W} ${DUPLEX_VIEW_H}`}
      className={styles.bookOptSvgPlain}
      role="img"
      aria-label={t('impose.preview.duplexAria')}
      style={{ fontVariantNumeric: 'tabular-nums' }}
      fontFamily="var(--q-font-ui), system-ui, sans-serif"
    >
      <FlipPanel imp={imp} rotated={backNeeds180} x={6} y={4} />
      <RegistrationPanel imp={imp} front={registrationFront} x={196} y={4} />
      <FeedOrderPanel imp={imp} tokens={feedTokens} y={110} />
      <CreepPanel
        imp={imp}
        spineFoldLayers={spineFoldLayers}
        maxSheets={maxSheets}
        caliperMm={caliperMm}
        suggestedCreepMm={suggestedCreepMm}
        showGuides={showGuides}
        y={168}
      />
    </svg>
  );
}

/** Transparent hit area so a panel's hover tip answers anywhere over it, not only on its strokes. */
function TipArea({ x, y, w, h }: { x: number; y: number; w: number; h: number }) {
  return <rect x={x} y={y} width={w} height={h} fill="transparent" pointerEvents="all" />;
}

function PanelTitle({ x, y, children }: { x: number; y: number; children: string }) {
  return (
    <text x={x} y={y} fontSize={9} fontWeight={650} fill={BENCH_INK}>
      {children}
    </text>
  );
}

function FlipPanel({
  imp,
  rotated,
  x,
  y,
}: {
  imp: ImpositionSpec;
  rotated: boolean;
  x: number;
  y: number;
}) {
  const { t } = useI18n();
  const portrait = imp.sheet_height_mm > imp.sheet_width_mm;
  const aspect = imp.sheet_width_mm / Math.max(1, imp.sheet_height_mm);
  const w = portrait ? 40 * aspect : 58;
  const h = portrait ? 40 : 58 / aspect;
  // The flip axis runs along the edge the printer turns the sheet on. A vertical axis is a book
  // turn; a horizontal one is a calendar turn.
  const longEdge = imp.flip_edge === 'long_edge';
  const axisVertical = longEdge ? portrait : !portrait;
  const fx = x + 14;
  const fy = y + 22 + (48 - h) / 2;
  const bx = x + 106;
  const glyph = (gx: number, gy: number, label: string, turned: boolean) => (
    <g transform={turned ? `rotate(180 ${gx + w / 2} ${gy + h / 2})` : undefined}>
      <line x1={gx + w * 0.3} y1={gy + h * 0.22} x2={gx + w * 0.7} y2={gy + h * 0.22} stroke={PAGE_INK_2} strokeWidth={1.1} />
      <text
        x={gx + w / 2}
        y={gy + h / 2 + 1}
        textAnchor="middle"
        dominantBaseline="central"
        fontSize={15}
        fontWeight={700}
        fill={PAGE_INK}
      >
        {label}
      </text>
    </g>
  );
  return (
    <g
      data-testid="impose-preview-flip"
      data-q-tip={rotated ? t('impose.preview.flipRotatedLine') : t('impose.preview.flipUprightLine')}
      data-q-tip-place="above"
    >
      <TipArea x={x} y={y} w={184} h={88} />
      <PanelTitle x={x} y={y + 10}>
        {t('impose.preview.flipTitle')}
      </PanelTitle>
      <rect x={fx} y={fy} width={w} height={h} rx={1.5} fill={PAPER} stroke={PAPER_RULE} />
      {glyph(fx, fy, '1', false)}
      {axisVertical ? (
        <line x1={fx} y1={fy - 4} x2={fx} y2={fy + h + 4} stroke={BENCH_ACCENT} strokeWidth={2.2} strokeLinecap="round" />
      ) : (
        <line x1={fx - 4} y1={fy} x2={fx + w + 4} y2={fy} stroke={BENCH_ACCENT} strokeWidth={2.2} strokeLinecap="round" />
      )}
      <path
        d={`M ${fx + w + 6} ${fy + h / 2 - 8} Q ${(fx + w + bx) / 2} ${fy + h / 2 - 22} ${bx - 6} ${fy + h / 2 - 8}`}
        fill="none"
        stroke={BENCH_INK_2}
        strokeWidth={1.1}
      />
      <path
        d={`M ${bx - 11} ${fy + h / 2 - 11} L ${bx - 6} ${fy + h / 2 - 8} L ${bx - 11} ${fy + h / 2 - 4}`}
        fill="none"
        stroke={BENCH_INK_2}
        strokeWidth={1.1}
      />
      <rect x={bx} y={fy} width={w} height={h} rx={1.5} fill={PAPER} stroke={PAPER_RULE} />
      {glyph(bx, fy, '2', rotated)}
      <text x={fx + w / 2} y={y + 82} textAnchor="middle" fontSize={7.6} fill={BENCH_INK_3}>
        {t('impose.preview.flipFront')}
      </text>
      <text x={bx + w / 2} y={y + 82} textAnchor="middle" fontSize={7.6} fill={BENCH_INK_3}>
        {t('impose.preview.flipPdfBack')}
      </text>
    </g>
  );
}

function RegistrationPanel({
  imp,
  front,
  x,
  y,
}: {
  imp: ImpositionSpec;
  front: SheetGeometry | null;
  x: number;
  y: number;
}) {
  const { t } = useI18n();
  const W = front?.sheet_w ?? imp.sheet_width_mm;
  const H = front?.sheet_h ?? imp.sheet_height_mm;
  const s = Math.min(150 / W, 62 / H);
  const sw = W * s;
  const sh = H * s;
  const ox = x + (176 - sw) / 2;
  const oy = y + 18 + (62 - sh) / 2;
  const dx = imp.back_offset_x_mm ?? 0;
  const dy = imp.back_offset_y_mm ?? 0;
  const maxAbs = Math.max(Math.abs(dx), Math.abs(dy));
  // Real offsets are fractions of a millimetre; exaggerate so the shift is visible, and say so.
  const k = maxAbs > 0 ? Math.min(40, Math.max(1, Math.round(7 / (maxAbs * s)))) : 1;
  const frames = (front?.cells ?? []).filter((c) => c.w > 0 && c.h > 0);
  const fx = (v: number) => ox + v * s;
  const fy = (v: number) => oy + (H - v) * s;
  return (
    <g
      data-testid="impose-preview-registration"
      data-q-tip={t('impose.preview.offsetLegend')}
      data-q-tip-place="above"
    >
      <TipArea x={x} y={y} w={176} h={100} />
      <PanelTitle x={x} y={y + 10}>
        {t('impose.preview.registrationTitle')}
      </PanelTitle>
      <rect x={ox} y={oy} width={sw} height={sh} rx={1.5} fill={PAPER} stroke={PAPER_RULE} />
      {frames.map((c) => (
        <rect
          key={`f-${c.col}-${c.row}`}
          x={fx(c.x)}
          y={fy(c.y + c.h)}
          width={c.w * s}
          height={c.h * s}
          fill="none"
          stroke={PAGE_INK_2}
          strokeWidth={0.9}
        />
      ))}
      {maxAbs > 0 &&
        frames.map((c) => (
          <rect
            key={`b-${c.col}-${c.row}`}
            x={fx(c.x) + dx * s * k}
            y={fy(c.y + c.h) - dy * s * k}
            width={c.w * s}
            height={c.h * s}
            fill={BENCH_ACCENT}
            fillOpacity={0.08}
            stroke={BENCH_ACCENT}
            strokeWidth={1}
            strokeDasharray="3 2"
          />
        ))}
      {maxAbs > 0 && k > 1 && (
        <text x={x} y={y + 96} fontSize={8} fill={BENCH_INK_3}>
          {t('impose.preview.offsetScale', { k })}
        </text>
      )}
    </g>
  );
}

function FeedOrderPanel({ imp, tokens, y }: { imp: ImpositionSpec; tokens: FeedToken[]; y: number }) {
  const { t } = useI18n();
  const mode = imp.duplex_mode ?? 'duplex';
  const caption =
    mode === 'manual_duplex'
      ? (imp.reverse_manual_backs ?? true)
        ? t('impose.preview.feedManualReversed')
        : t('impose.preview.feedManual')
      : mode === 'fronts_only'
        ? t('impose.preview.feedFronts')
        : mode === 'backs_only'
          ? (imp.reverse_manual_backs ?? true)
            ? t('impose.preview.feedBacksReversed')
            : t('impose.preview.feedBacks')
          : t('impose.preview.feedDuplex');
  const tw = 26;
  const gapW = 14;
  const xs = tokens.reduce<number[]>(
    (acc, _tok, i) => [...acc, i === 0 ? 6 : acc[i - 1] + (tokens[i - 1].kind === 'gap' ? gapW : tw + 4)],
    [],
  );
  return (
    <g
      data-testid="impose-preview-feed-order"
      data-q-tip={caption}
      data-q-tip-place="above"
    >
      <TipArea x={0} y={y - 6} w={DUPLEX_VIEW_W} h={42} />
      <PanelTitle x={6} y={y + 4}>
        {t('impose.preview.feedTitle')}
      </PanelTitle>
      {tokens.map((tok, i) => {
        if (tok.kind === 'gap') {
          const gx = xs[i];
          return tok.n === -1 ? (
            <line key={i} x1={gx + gapW / 2} y1={y + 12} x2={gx + gapW / 2} y2={y + 30} stroke={BENCH_INK_3} strokeWidth={1} />
          ) : (
            <text key={i} x={gx + gapW / 2} y={y + 24} textAnchor="middle" fontSize={9} fill={BENCH_INK_3}>
              …
            </text>
          );
        }
        const gx = xs[i];
        return (
          <g key={i}>
            <rect
              x={gx}
              y={y + 12}
              width={tw}
              height={18}
              rx={2}
              fill={PAPER}
              stroke={tok.kind === 'back' ? BENCH_ACCENT : PAPER_RULE}
              strokeWidth={tok.kind === 'back' ? 1.2 : 1}
            />
            <text x={gx + tw / 2} y={y + 24.5} textAnchor="middle" fontSize={8.4} fontWeight={650} fill={PAGE_INK}>
              {tok.kind === 'front'
                ? t('impose.preview.frontToken', { n: tok.n })
                : t('impose.preview.backToken', { n: tok.n })}
            </text>
          </g>
        );
      })}
    </g>
  );
}

/** Bifolia drawn in the creep cross-section; whole sheets are sampled to stay under it. */
const MAX_CREEP_BIFOLIA = 8;

function CreepPanel({
  imp,
  spineFoldLayers,
  maxSheets,
  caliperMm,
  suggestedCreepMm,
  showGuides,
  y,
}: {
  imp: ImpositionSpec;
  spineFoldLayers: number;
  maxSheets: number;
  caliperMm: number;
  /** The core's fore-edge drift for the largest signature; `null` until a summary arrives. */
  suggestedCreepMm: number | null;
  showGuides: boolean;
  y: number;
}) {
  const { t, formatNumber } = useI18n();
  const k = Math.max(1, maxSheets);
  // A folded quarto sheet is 2 nested bifolia, octavo 4, sextodecimo 8. The engine compensates
  // every nested bifolium individually by its physical depth (`sheet * perSheet + leaf_depth`).
  const perSheet = Math.max(1, spineFoldLayers);
  const bifolia = k * perSheet;
  const creep = imp.creep_mm ?? 0;
  const step = bifolia > 1 ? creep / (bifolia - 1) : 0;
  const nDraw = Math.min(k, Math.max(1, Math.floor(MAX_CREEP_BIFOLIA / perSheet)));
  const sheetIdxs = Array.from({ length: nDraw }, (_, j) =>
    nDraw > 1 ? Math.round((j * (k - 1)) / (nDraw - 1)) : 0,
  );

  const cy = y + 62;
  const spineX = 58;
  const g = Math.min(8, 40 / bifolia);
  const halfLen = 296;
  // Each bifolium wraps the layers inside it, so its fore-edge sits one bend (π·g/2) further out.
  // That push-out stands for one caliper, which fixes the drawing's mm → px scale.
  const pushPx = (Math.PI * g) / 2;
  const caliper = Math.max(0.01, caliperMm);
  const pxPerMm = pushPx / caliper;
  // Along the paper from the fold; past the largest bend (π·40/2) so blocks sit on the flat leaf.
  const blockStart = 72;
  const blockLen = 160;
  const blockOff = Math.min(1.1, g * 0.4);
  const blockW = Math.min(1.6, g * 0.55);

  const leaves =
    perSheet >= MAX_CREEP_BIFOLIA && k > 1
      ? // Multi-sheet 16mo has 8+ bifolia per sheet: sample across the full 0..bifolia-1 range
        // so the cross-section still shows both outer and innermost (maximum-creep) bifolia.
        Array.from({ length: MAX_CREEP_BIFOLIA }, (_, idx) => {
          const j = Math.round((idx * (bifolia - 1)) / (MAX_CREEP_BIFOLIA - 1));
          const r = (bifolia - j) * g;
          const bend = (Math.PI * r) / 2;
          const end = spineX + halfLen - bend;
          const shift = Math.min(70, step * j * pxPerMm);
          const b0 = spineX + blockStart - bend - shift;
          return { key: j, outerOfSheet: j % perSheet === 0, r, end, b0, b1: b0 + blockLen };
        })
      : sheetIdxs.flatMap((sheet) =>
          Array.from({ length: perSheet }, (_, m) => {
            const j = sheet * perSheet + m;
            const r = (bifolia - j) * g;
            const bend = (Math.PI * r) / 2;
            const end = spineX + halfLen - bend;
            const shift = Math.min(70, step * j * pxPerMm);
            const b0 = spineX + blockStart - bend - shift;
            return { key: j, outerOfSheet: m === 0, r, end, b0, b1: b0 + blockLen };
          }),
        );
  const outer = leaves[0];
  const drawn = bifolia > 1;
  const fmt = (mm: number) => formatNumber(mm, 2, 2);

  const line = !drawn
    ? null
    : creep > 0
      ? t('impose.preview.creepLine', {
          total: formatNumber(creep, 2, 2),
          step: formatNumber(step, 3, 3),
        })
      : suggestedCreepMm !== null
        ? t('impose.preview.creepNone', { drift: fmt(suggestedCreepMm) })
        : null;

  return (
    <g
      data-testid="impose-preview-creep"
      data-bifolia-per-sheet={perSheet}
      data-drawn-bifolia={leaves.length}
    >
      <PanelTitle x={6} y={y + 4}>
        {t('impose.preview.creepTitle')}
      </PanelTitle>
      <text x={DUPLEX_VIEW_W - 6} y={y + 4} textAnchor="end" fontSize={7.6} fill={BENCH_INK_3}>
        {t('impose.preview.creepExaggerated')}
      </text>
      {!drawn ? (
        <text x={6} y={cy} fontSize={8.4} fill={BENCH_INK_2}>
          {t('impose.preview.creepSingleSheet')}
        </text>
      ) : (
        <>
          <text x={spineX - outer.r} y={cy + outer.r + 14} fontSize={7.6} fill={BENCH_INK_3}>
            {t('impose.preview.spine')}
          </text>
          <text x={outer.end} y={cy + outer.r + 14} textAnchor="middle" fontSize={7.6} fill={BENCH_INK_3}>
            {t('impose.preview.foreEdge')}
          </text>
          {leaves.map((l) => (
            <g key={l.key}>
              {/* A printed sheet's outer bifolium carries its outline; bifolia folded inside it are lighter. */}
              <path
                d={`M ${l.end} ${cy - l.r} L ${spineX} ${cy - l.r} A ${l.r} ${l.r} 0 0 0 ${spineX} ${cy + l.r} L ${l.end} ${cy + l.r}`}
                fill="none"
                stroke={l.outerOfSheet ? BENCH_INK_2 : BENCH_INK_3}
                strokeWidth={l.outerOfSheet ? 0.9 : 0.6}
              />
              {/* Printed text block on each leaf: creep pulls inner sheets toward the spine. */}
              <line
                x1={l.b0}
                y1={cy - l.r - blockOff}
                x2={l.b1}
                y2={cy - l.r - blockOff}
                stroke={BENCH_ACCENT}
                strokeWidth={blockW}
              />
              <line
                x1={l.b0}
                y1={cy + l.r + blockOff}
                x2={l.b1}
                y2={cy + l.r + blockOff}
                stroke={BENCH_ACCENT}
                strokeWidth={blockW}
              />
            </g>
          ))}
          {/* Where the outer sheet's text block ends: inner blocks line up with it at the ideal creep. */}
          <line
            x1={outer.b1}
            y1={cy - outer.r - 6}
            x2={outer.b1}
            y2={cy + outer.r + 6}
            stroke={BENCH_INK_3}
            strokeWidth={0.8}
            strokeDasharray="1.5 2"
          />
          {showGuides && (
            <line
              className={`${studioStyles.npGuide} ${studioStyles.npGuideBench}`}
              x1={outer.end}
              y1={cy - outer.r - 8}
              x2={outer.end}
              y2={cy + outer.r + 8}
            />
          )}
        </>
      )}
      {line && (
        <text x={6} y={y + 131} fontSize={8} fill={BENCH_INK_2}>
          {line}
        </text>
      )}
    </g>
  );
}
