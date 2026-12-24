import type { ReadableBlock, TextAlign } from '@/client/types';
import type { EditTextMark } from '@/state/store/types';
import { InlineRuns, type InlineRunsProps, plainMarksHold } from './InlineRuns';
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


type Review = Pick<InlineRunsProps, 'marks' | 'showAfter' | 'onClickMark' | 'footnoteLabel'>;

/** Consume one level of the core's leaf paths, keeping the sample's occurrence keys intact. */
function childMarks(marks: Review['marks']): EditTextMark[][] {
  const grouped: EditTextMark[][] = [];
  for (const mark of marks ?? []) {
    if (!mark.leaf?.length) continue;
    const [index, ...leaf] = mark.leaf;
    (grouped[index] ??= []).push({
      ...mark,
      leaf: leaf.length ? leaf : undefined,
      // A change stays inside one item, cell or child, so its result goes in there too.
      runs: mark.runs?.map((run) => ({ ...run, path: run.path.slice(1) })),
    });
  }
  return grouped;
}

/** The card shows only the caption. Its full block text also contains the figure label.
 * Inside a quote that text keeps the caption's original padding, even in nested quotes. */
export function CaptionRuns({
  block,
  sampleText,
  marks,
  ...review
}: Review & { block: ReadableBlock; sampleText?: string }) {
  const caption = block.caption;
  if (!caption || !marks?.length) return caption;

  let base = block.text.length - caption.length;
  if (sampleText !== undefined) {
    const first = marks[0];
    if (first.plainStart == null) return caption;
    const raw = sampleText.slice(first.plainStart - first.start);
    base = sampleText.length - raw.trimStart().length;
    if (!sampleText.startsWith(caption, base)) return caption;
  }

  const local = (pos: number) => Math.min(caption.length, Math.max(0, pos - base));
  const placed = marks.map((mark) => {
    const plainStart = local(mark.plainStart ?? base);
    const plainEnd = local(mark.plainEnd ?? base);
    let expect = mark.expect;
    if (expect && expect.length !== plainEnd - plainStart) {
      if (plainStart === 0) expect = expect.trimStart();
      if (plainEnd === caption.length) expect = expect.trimEnd();
    }
    return { ...mark, plainStart, plainEnd, expect };
  });
  return <InlineRuns {...review} fallbackText={caption} marks={placed} />;
}

/** Semantic Text view for manuscript blocks without an inline editor. */
export function ReadOnlyBlockContent({
  block,
  bookDir,
  sceneBreakGlyph,
  marks,
  sampleText,
  ...review
}: Review & {
  block: ReadableBlock;
  bookDir: 'ltr' | 'rtl';
  sceneBreakGlyph: string;
  sampleText?: string;
}) {
  if (block.kind === 'scene_break') {
    return (
      <div className={styles.msSceneBreak} aria-label={block.text}>
        {sceneBreakGlyph || block.text}
      </div>
    );
  }
  if (block.kind === 'paragraph' || block.kind === 'heading' || block.kind === 'preformatted') {
    return <InlineRuns {...review} inlines={block.inlines} fallbackText={block.text} marks={marks} />;
  }
  if (block.kind === 'image' && block.caption) {
    return (
      <div className={styles.blockTextReadonly} dir={bookDir}>
        {block.text.slice(0, -block.caption.length)}
        <CaptionRuns {...review} block={block} marks={marks} sampleText={sampleText} />
      </div>
    );
  }

  const current = marks?.length && sampleText === undefined && !plainMarksHold(block.text, marks)
    ? undefined
    : marks;
  const byChild = childMarks(current);
  if (block.kind === 'blockquote' && block.children?.length) {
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
            <ReadOnlyBlockContent
              {...review}
              block={child}
              bookDir={bookDir}
              sceneBreakGlyph={sceneBreakGlyph}
              marks={byChild[child.index]}
              sampleText={sampleText ?? block.text}
            />
          </div>
        ))}
      </blockquote>
    );
  }
  if ((block.kind === 'ordered_list' || block.kind === 'unordered_list') && block.list_items?.length) {
    const ListTag = block.kind === 'ordered_list' ? 'ol' : 'ul';
    return (
      <ListTag className={styles.msList} dir={bookDir}>
        {block.list_items.map((item, idx) => (
          <li key={idx}>
            <InlineRuns {...review} inlines={item} fallbackText="" marks={byChild[idx]} />
          </li>
        ))}
      </ListTag>
    );
  }
  if (block.kind === 'table' && (block.table_headers?.length || block.table_rows?.length)) {
    const headers = childMarks(byChild[0]);
    return (
      <div className={styles.msTableWrap} dir={bookDir}>
        <table className={styles.msTable}>
          {!!block.table_headers?.length && (
            <thead>
              <tr>
                {block.table_headers.map((cell, ci) => (
                  <th key={ci}>
                    <InlineRuns {...review} inlines={cell} fallbackText="" marks={headers[ci]} />
                  </th>
                ))}
              </tr>
            </thead>
          )}
          {!!block.table_rows?.length && (
            <tbody>
              {block.table_rows.map((row, ri) => {
                const cells = childMarks(byChild[ri + 1]);
                return (
                  <tr key={ri}>
                    {row.map((cell, ci) => (
                      <td key={ci}>
                        <InlineRuns {...review} inlines={cell} fallbackText="" marks={cells[ci]} />
                      </td>
                    ))}
                  </tr>
                );
              })}
            </tbody>
          )}
        </table>
      </div>
    );
  }
  const fallback = (
    <div className={styles.blockTextReadonly} dir={bookDir}>
      <InlineRuns {...review} fallbackText={block.text} marks={current} />
    </div>
  );
  return block.kind === 'blockquote' ? (
    <blockquote className={styles.msBlockQuote} dir={bookDir}>{fallback}</blockquote>
  ) : fallback;
}
