import React, { useEffect, useRef, useState } from 'react';
import { type I18nContextValue, useI18n } from '@/i18n';
import { type filenameEdges, QFilename } from '@/ui';
import styles from './Inspector.module.css';

export const INSPECTOR_PAGE_STEP = 50;

/** Formats a signed typographic delta with typographic minus (`−`) for Inspector rows. */
export function formatSignedDelta(
  val: number,
  minDecimals: number,
  formatNumber: I18nContextValue['formatNumber'],
): string {
  const sign = val > 0 ? '+' : val < 0 ? '−' : '';
  // Trial reductions can carry one more digit than the usual override values.
  return `${sign}${formatNumber(Math.abs(val), minDecimals + 1, minDecimals)}`;
}

export interface InspectorRowProps {
  title?: string;
  capitalizeTitle?: boolean;
  filenameEdges?: ReturnType<typeof filenameEdges>;
  /** Reserve a line for the result while an unchecked short page has no outcome yet. */
  outcomeSlot?: React.ReactNode;
  meta?: React.ReactNode;
  /** Text that wraps, for findings described in words. */
  detail?: React.ReactNode;
  quote?: string;
  actions?: React.ReactNode;
  current?: boolean;
  tutorialChange?: boolean;
  testId?: string;
}

/** A few words in a row or note. Hover, focus and long-press give the rest, and screen readers read both. */
export function InspectorBrief({ text, tip, testId }: { text: string; tip: string; testId?: string }) {
  return (
    <span className={styles.rowBrief} role="note" tabIndex={0} data-q-tip={tip} data-testid={testId}>
      {text}
      <span className="q-sr-only"> {tip}</span>
    </span>
  );
}

/** Shared Craft Inspector finding row (`Inspector` spec 2.9). */
export function InspectorRow({
  title,
  capitalizeTitle = false,
  filenameEdges: edges,
  outcomeSlot,
  meta,
  detail,
  quote,
  actions,
  current = false,
  tutorialChange,
  testId,
}: InspectorRowProps) {
  return (
    <div
      className={styles.row}
      aria-current={current ? 'true' : undefined}
      data-tutorial-change={tutorialChange ? '' : undefined}
      data-testid={testId}
    >
      <div className={styles.rowMain}>
        {title && (
          <div className={styles.rowHead}>
            <strong
              data-q-tip={title}
              className={`${styles.rowTitle} ${capitalizeTitle ? styles.rowTitleCap : ''}`}
            >
              {edges ? <QFilename name={title} fixed edges={edges} /> : title}
            </strong>
            {outcomeSlot !== undefined && (
              <span className={styles.rowOutcomeSlot}>{outcomeSlot}</span>
            )}
          </div>
        )}
        {meta && <div className={styles.rowMeta}>{meta}</div>}
        {detail && <div className={styles.rowDetail}>{detail}</div>}
        {quote && <div className={styles.rowQuote}>{`“${quote}”`}</div>}
      </div>
      {actions && <div className={styles.rowActions}>{actions}</div>}
    </div>
  );
}

export interface CappedSectionListProps<T> {
  items: readonly T[];
  /** Index of the currently highlighted item (auto-expands enough pages to mount it). */
  activeIndex?: number;
  /** Key prefix that resets the page cap when the underlying book/section changes. */
  resetKey: string;
  renderRow: (item: T, index: number) => React.ReactNode;
  showMoreTestId?: string;
}

/**
 * Mounts at most 50 rows initially and grows in steps of 50 via "Show more" so 3,000-row compiles
 * stay instant while supporting variable-height rows (`Inspector` spec 2.9).
 */
export function CappedSectionList<T>({
  items,
  activeIndex = -1,
  resetKey,
  renderRow,
  showMoreTestId,
}: CappedSectionListProps<T>) {
  const { t, formatNumber } = useI18n();
  // Returning from a phone peek remounts this list. Keep the row mounted after its one-shot reveal.
  const activeLimit = Math.max(1, Math.ceil((activeIndex + 1) / INSPECTOR_PAGE_STEP)) * INSPECTOR_PAGE_STEP;
  const [pageState, setPageState] = useState({ resetKey, limit: activeLimit });
  const pendingFocusIdxRef = useRef<number | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);

  const limit = pageState.resetKey === resetKey ? pageState.limit : INSPECTOR_PAGE_STEP;
  const effectiveLimit = Math.max(limit, activeLimit);

  useEffect(() => {
    const idx = pendingFocusIdxRef.current;
    if (idx === null) return;
    pendingFocusIdxRef.current = null;
    const rowEl = listRef.current?.children.item(idx);
    if (rowEl instanceof HTMLElement) {
      const focusable = rowEl.querySelector<HTMLElement>(
        'button, [tabindex="0"], a, input, select',
      );
      focusable?.focus();
    }
  }, [limit]);

  const shown = items.slice(0, effectiveLimit);
  const remaining = items.length - shown.length;

  return (
    <>
      <div ref={listRef} className={styles.cappedList}>
        {shown.map((item, idx) => renderRow(item, idx))}
      </div>
      {remaining > 0 && (
        <button
          type="button"
          className={styles.showMoreBtn}
          data-testid={showMoreTestId}
          onClick={() => {
            pendingFocusIdxRef.current = shown.length;
            setPageState({
              resetKey,
              limit: Math.max(limit, effectiveLimit) + INSPECTOR_PAGE_STEP,
            });
          }}
        >
          <span>{t('edit.showMore')}</span>
          <span className={styles.showMoreLeft}>{formatNumber(remaining, 0)}</span>
        </button>
      )}
    </>
  );
}
