import { type CSSProperties, useMemo } from 'react';
import type { ImpositionFormat, SignaturePlan } from '@/client/types';
import { buildSignatureRuns, signatureSlot } from '@/features/canvas/signatureRuns';
import { revealCurrentSignature } from '@/features/canvas/useActiveSignature';
import { pageRefFormatter, useI18n } from '@/i18n';
import { QBadge, QButton } from '@/ui';
import { Download } from '@/ui/icons';
import { type SignaturesPart, signatureRowTestId } from './signaturesModel';
import styles from './SignatureMap.module.css';

const FORMAT_BADGE_KEY = {
  folio: 'impose.preview.formatFolio',
  quarto: 'impose.preview.formatQuarto',
  octavo: 'impose.preview.formatOctavo',
  sextodecimo: 'impose.preview.formatSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

const SLOT_TIP = {
  blank: 'sig.slotBlank',
  front_flyleaf: 'sig.slotFrontFlyleaf',
  back_flyleaf: 'sig.slotBackFlyleaf',
} as const;

const SLOT_PART = {
  blank: 'blank',
  front_flyleaf: 'frontFlyleaf',
  back_flyleaf: 'backFlyleaf',
} as const satisfies Record<keyof typeof SLOT_TIP, SignaturesPart>;

/** A part the map draws: the squares and legend keys a Blanks & flyleaves setting places. */
export type MapPart = Exclude<SignaturesPart, 'gathering'>;

/** Hover and click on the map's squares and legend keys, shared by the legend and the rows. */
export interface MapPartPointer {
  /** The part lit by the pointer, else by the field in focus or under the pointer. */
  linked: MapPart | null;
  onPointerOver: (event: React.PointerEvent) => void;
  onPointerLeave: () => void;
  onClick: (event: React.MouseEvent) => void;
}

/** Builds the pointer wiring for the map from the part a field lights and the hovered part. */
export function mapPartPointer(
  activePart: SignaturesPart | null,
  hovered: MapPart | null,
  onHover: (part: MapPart | null) => void,
  onPartClick: (part: MapPart) => void,
): MapPartPointer {
  const partOf = (target: EventTarget | null) =>
    target instanceof Element
      ? (target.closest('[data-link]')?.getAttribute('data-link') as MapPart | null | undefined) ?? null
      : null;
  return {
    linked: hovered ?? (activePart === 'gathering' ? null : activePart),
    onPointerOver: (event) => onHover(partOf(event.target)),
    onPointerLeave: () => onHover(null),
    onClick: (event) => {
      const part = partOf(event.target);
      if (part) onPartClick(part);
    },
  };
}

function linkAttrs(part: MapPart, lit: boolean) {
  return { 'data-link': part, 'data-linked': lit ? '' : undefined };
}

export interface SignatureMapLegendProps {
  plan: SignaturePlan;
  format: ImpositionFormat;
  /** The print pass the downloads make, when it is not both sides at once. */
  pass: { label: string; warn: boolean } | null;
  /** The plan comes from the word-count estimate of a book not yet typeset. */
  estimated: boolean;
  pointer: MapPartPointer;
}

/**
 * The key to the map's squares, with their counts, and what every download makes: the fold and,
 * when it is not both sides at once, the print pass. It stays above the rows as they scroll.
 */
export function SignatureMapLegend({ plan, format, pass, estimated, pointer }: SignatureMapLegendProps) {
  const { t } = useI18n();
  const { linked, ...handlers } = pointer;
  return (
    <div className={styles.legend} data-testid="sig-dialog-legend" {...handlers}>
      <span className={styles.legendItem}>
        <span className={`${styles.sq} ${styles.sqText}`} aria-hidden="true" />
        {t('sig.legendText')} ({plan.logical_pages})
      </span>
      <span className={styles.legendItem} {...linkAttrs('blank', linked === 'blank')}>
        <span className={`${styles.sq} ${styles.sqBlank}`} aria-hidden="true" />
        {t('sig.legendBlank')} ({plan.blank_pages})
      </span>
      <span
        className={styles.legendItem}
        {...linkAttrs('frontFlyleaf', linked === 'frontFlyleaf' || linked === 'backFlyleaf')}
      >
        <span className={`${styles.sq} ${styles.sqFlyleaf}`} aria-hidden="true" />
        {t('sig.legendFlyleaf')} ({plan.front_flyleaf_pages + plan.back_flyleaf_pages})
      </span>
      <span className={styles.badges}>
        <QBadge tone="accent">{t(FORMAT_BADGE_KEY[format])}</QBadge>
        {pass && (
          <QBadge tone={pass.warn ? 'warn' : 'neutral'} testId="sig-dialog-pass">
            <Download size={12} aria-hidden="true" />
            <span>{pass.label}</span>
          </QBadge>
        )}
        {estimated && (
          <QBadge tone="neutral" testId="sig-dialog-estimated-badge" title={t('sig.estimatedTip')}>
            {t('sig.estimated')}
          </QBadge>
        )}
      </span>
    </div>
  );
}

export interface SignatureMapRowsProps {
  plan: SignaturePlan;
  /** Names the print pass to each download button, when there is one. */
  passId: string | undefined;
  /** A change still on its way may renumber the rows. */
  busy: boolean;
  /** The signature of the sheet the canvas shows, or 0. */
  activeSig: number;
  pointer: MapPartPointer;
  onJump: (sig: number) => void;
  onDownload: (sig: number) => void;
}

/**
 * One row per signature: its pages, blanks and flyleaves in folding order, its sheet in the canvas
 * and its own PDF. Blank and flyleaf squares lead to the setting that places them.
 */
export function SignatureMapRows({ plan, passId, busy, activeSig, pointer, onJump, onDownload }: SignatureMapRowsProps) {
  const { t, tp } = useI18n();
  const { linked, ...handlers } = pointer;
  const rows = useMemo(
    () => buildSignatureRuns(plan, { emptyLabel: t('sig.rowBlanksOnly'), pageRef: pageRefFormatter(t) }),
    [plan, t],
  );

  const slots = (start: number, count: number) => (
    <span className={styles.half}>
      {Array.from({ length: count }, (_, i) => {
        const slot = signatureSlot(plan, start + i);
        if (typeof slot === 'number') {
          return <span key={i} data-q-tip={t('sig.slotPage', { page: slot })} className={`${styles.sq} ${styles.sqText}`} />;
        }
        const part = SLOT_PART[slot];
        const kind = slot === 'blank' ? styles.sqBlank : styles.sqFlyleaf;
        return (
          <span key={i} data-q-tip={t(SLOT_TIP[slot])} className={`${styles.sq} ${kind}`} {...linkAttrs(part, linked === part)} />
        );
      })}
    </span>
  );

  return (
    <div className={styles.map} data-testid="signature-map" {...handlers}>
      <div className={styles.list} role="list" aria-label={t('sig.mapLabel')}>
        {rows.map((row) => {
          const current = row.sig === activeSig;
          return (
            <div
              key={row.sig}
              role="listitem"
              ref={current ? revealCurrentSignature : undefined}
              aria-current={current || undefined}
              className={`${styles.row} ${current ? styles.rowActive : ''}`}
              data-testid={signatureRowTestId(row.sig)}
            >
              <div className={styles.rowMain}>
                <span className={styles.range}>
                  <QBadge tone={current ? 'accent' : 'neutral'} className={styles.sigBadge}>
                    {t('sig.badge', { sig: row.sig })}
                  </QBadge>
                  <span className={styles.pages}>{row.rangeLabel}</span>
                </span>
                <span className={styles.plan}>
                  <span className={styles.strip} style={{ '--half-slots': row.pageCount / 2 } as CSSProperties}>
                    {slots(row.pageOffset, row.pageCount / 2)}
                    {slots(row.pageOffset + row.pageCount / 2, row.pageCount / 2)}
                  </span>
                  <span className={styles.sheets}>{tp('sig.sheetCount', row.sheets)}</span>
                </span>
              </div>
              <div className={styles.rowActions}>
                <QButton
                  variant="ghost"
                  size="xs"
                  disabled={busy}
                  testId={`sig-dialog-jump-${row.sig}`}
                  onClick={() => onJump(row.sig)}
                >
                  {t('sig.jumpToSheet')}
                </QButton>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Download size={12} />}
                  title={t('sig.downloadSingle', { sig: row.sig })}
                  ariaLabel={t('sig.downloadSingle', { sig: row.sig })}
                  ariaDescribedBy={passId}
                  disabled={busy}
                  testId={`sig-dialog-download-${row.sig}`}
                  onClick={() => onDownload(row.sig)}
                >
                  {t('sig.pdf')}
                </QButton>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
