import type { ReadableBlock, TextAlign } from '@/client/types';
import { InlineRuns } from './InlineRuns';
import styles from './TextEditView.module.css';

/** The `data-align` value for a block: its own alignment, or `inherit` for the book default. */
export function alignAttr(align?: TextAlign | null): 'left' | 'center' | 'right' | 'inherit' {
  return align ?? 'inherit';
}

/** The manuscript heading style for a heading level: major (1-2), sub (3), or minor (4-6). */
export function headingClass(level?: number | null): string {
  const clamped = Math.min(6, Math.max(1, level ?? 2));
  if (clamped <= 2) return styles.msHeadingMajor;
  if (clamped === 3) return styles.msHeadingSub;
  return styles.msHeadingMinor;
}

/**
 * Text view rendering of a block that is not edited in place: scene break, block quote, list,
 * table, or any other kind as plain text.
 */
export function ReadOnlyBlockContent({
  block,
  bookDir,
  sceneBreakGlyph,
  footnoteLabel,
}: {
  block: ReadableBlock;
  bookDir: 'ltr' | 'rtl';
  sceneBreakGlyph: string;
  footnoteLabel: string;
}) {
  if (block.kind === 'scene_break') {
    return (
      <div className={styles.msSceneBreak} aria-label={block.text}>
        {sceneBreakGlyph || block.text}
      </div>
    );
  }
  if (block.kind === 'blockquote') {
    if (block.children && block.children.length > 0) {
      return (
        <blockquote className={styles.msBlockQuote} dir={bookDir}>
          {block.children.map((child) => (
            <div
              key={child.index}
              className={
                child.kind === 'heading'
                  ? `${styles.msQuoteItem} ${headingClass(child.heading_level)}`
                  : child.kind === 'preformatted'
                    ? `${styles.msQuoteItem} ${styles.msPre}`
                    : styles.msQuoteItem
              }
              data-align={alignAttr(child.align)}
            >
              {child.kind === 'paragraph' ||
              child.kind === 'heading' ||
              child.kind === 'preformatted' ? (
                <InlineRuns
                  inlines={child.inlines}
                  fallbackText={child.text}
                  footnoteLabel={footnoteLabel}
                />
              ) : (
                <ReadOnlyBlockContent
                  block={child}
                  bookDir={bookDir}
                  sceneBreakGlyph={sceneBreakGlyph}
                  footnoteLabel={footnoteLabel}
                />
              )}
            </div>
          ))}
        </blockquote>
      );
    }
    return (
      <blockquote className={styles.msBlockQuote} dir={bookDir}>
        <div className={styles.blockTextReadonly}>{block.text}</div>
      </blockquote>
    );
  }
  if (block.kind === 'ordered_list' || block.kind === 'unordered_list') {
    if (block.list_items && block.list_items.length > 0) {
      const ListTag = block.kind === 'ordered_list' ? 'ol' : 'ul';
      return (
        <ListTag className={styles.msList} dir={bookDir}>
          {block.list_items.map((item, idx) => (
            <li key={idx}>
              <InlineRuns inlines={item} fallbackText="" footnoteLabel={footnoteLabel} />
            </li>
          ))}
        </ListTag>
      );
    }
    return (
      <div className={styles.blockTextReadonly} dir={bookDir}>
        {block.text}
      </div>
    );
  }
  if (block.kind === 'table') {
    const hasHeaders = Boolean(block.table_headers && block.table_headers.length > 0);
    const hasRows = Boolean(block.table_rows && block.table_rows.length > 0);
    if (hasHeaders || hasRows) {
      return (
        <div className={styles.msTableWrap} dir={bookDir}>
          <table className={styles.msTable}>
            {hasHeaders && (
              <thead>
                <tr>
                  {block.table_headers!.map((cell, ci) => (
                    <th key={ci}>
                      <InlineRuns inlines={cell} fallbackText="" footnoteLabel={footnoteLabel} />
                    </th>
                  ))}
                </tr>
              </thead>
            )}
            {hasRows && (
              <tbody>
                {block.table_rows!.map((row, ri) => (
                  <tr key={ri}>
                    {row.map((cell, ci) => (
                      <td key={ci}>
                        <InlineRuns inlines={cell} fallbackText="" footnoteLabel={footnoteLabel} />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            )}
          </table>
        </div>
      );
    }
  }
  return (
    <div className={styles.blockTextReadonly} dir={bookDir}>
      {block.text}
    </div>
  );
}
