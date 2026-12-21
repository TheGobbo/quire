import { Fragment, type ReactNode } from 'react';
import type { Inline } from '@/client/types';
import type { EditTextMark } from '@/state/store/types';
import styles from './TextEditView.module.css';

export interface InlineRunsProps {
  inlines?: readonly Inline[] | null;
  fallbackText: string;
  footnoteLabel: string;
  marks?: readonly EditTextMark[];
  /** Draws each mark's `after` text in place of the current text: the result of the changes. */
  showAfter?: boolean;
  onClickMark?: (key: string) => void;
}

interface TextMarkSpan {
  key: string;
  start: number;
  end: number;
  current: boolean;
  skipped: boolean;
  /** The change's result, drawn in place of the span; `''` is a deletion, drawn struck through. */
  after?: string;
  /** A later leaf of a change whose result is drawn on its first leaf. */
  continuation?: boolean;
}

function renderMarkedText(
  text: string,
  spans: readonly TextMarkSpan[],
  keyPrefix: string,
  onClickMark?: (key: string) => void,
): ReactNode {
  if (spans.length === 0 || text.length === 0) return text;
  const sorted = [...spans]
    .map((s) => ({
      ...s,
      start: Math.max(0, Math.min(text.length, s.start)),
      end: Math.max(0, Math.min(text.length, s.end)),
    }))
    // A match wholly inside trimmed caption padding can insert visible text at the edge.
    .filter((s) => s.end > s.start || (s.start === s.end && !s.skipped && s.after?.trim()))
    .sort((a, b) => a.start - b.start || a.end - b.end);

  if (sorted.length === 0) return text;

  const out: ReactNode[] = [];
  let cursor = 0;
  for (let i = 0; i < sorted.length; i++) {
    const span = sorted[i];
    if (span.start < cursor) continue;
    if (span.start > cursor) {
      out.push(<Fragment key={`${keyPrefix}-t-${i}`}>{text.slice(cursor, span.start)}</Fragment>);
    }
    // An unticked change keeps its text: it will not apply. A deletion stays visible and clickable
    // as its removed text struck through, inside `<del>` so it is also read as removed; a
    // replacement is drawn once, on the change's first leaf.
    const isResult = span.after !== undefined && !span.skipped;
    const deleted = isResult && span.after === '';
    if (isResult && !deleted && span.continuation) {
      cursor = span.end;
      continue;
    }
    const shown = isResult && !deleted ? span.after : text.slice(span.start, span.end);
    const cls = [
      styles.edHit,
      span.current ? styles.edHitCurrent : '',
      span.skipped ? styles.edHitSkipped : '',
      deleted ? styles.edHitDeleted : isResult ? styles.edHitResult : '',
    ]
      .filter(Boolean)
      .join(' ');
    out.push(
      <mark
        key={`${keyPrefix}-m-${i}`}
        className={cls}
        data-ed-mark-key={span.key}
        data-ed-result={isResult ? '' : undefined}
        data-ed-deleted={deleted ? '' : undefined}
        aria-current={span.current ? 'true' : undefined}
        onClick={
          onClickMark
            ? (e) => {
                e.stopPropagation();
                onClickMark(span.key);
              }
            : undefined
        }
      >
        {deleted ? <del>{shown}</del> : shown}
      </mark>,
    );
    cursor = span.end;
  }
  if (cursor < text.length) {
    out.push(<Fragment key={`${keyPrefix}-tail`}>{text.slice(cursor)}</Fragment>);
  }
  return out;
}

/** The text of the leaf at `path` (`[1, 0]` is the first run inside the second inline), if any. */
function leafText(inlines: readonly Inline[], path: readonly number[]): string | null {
  let list: readonly Inline[] = inlines;
  for (const [depth, index] of path.entries()) {
    const node = list[index];
    if (!node) return null;
    const last = depth === path.length - 1;
    switch (node.type) {
      case 'text':
      case 'superscript':
      case 'subscript':
        return last ? node.data : null;
      case 'ruby':
        return last ? node.data.base : null;
      case 'strong':
      case 'emphasis':
      case 'footnote':
        if (last) return null;
        list = node.data;
        break;
      case 'line_break':
        return null;
    }
  }
  return null;
}

/**
 * Whether every mark of the block still finds the text the scan read at its place. One stale
 * mark means the block was edited or applied since the scan, so none of its marks is drawn:
 * a half-drawn change or a quote curled the wrong way would read as the result.
 */
function marksHold(marks: readonly EditTextMark[], readAt: (m: EditTextMark) => string | null): boolean {
  return marks.every((m) => {
    if (m.expect === undefined) return true;
    const text = readAt(m);
    return text !== null && text.slice(m.start, m.end) === m.expect;
  });
}

/** A plain projection needs one span per occurrence, including changes crossing inline leaves. */
function plainMarks(marks: readonly EditTextMark[]): EditTextMark[] {
  const placed = new Map<string, EditTextMark>();
  for (const m of marks) {
    if (m.plainStart == null || m.plainEnd == null) continue;
    const first = placed.get(m.key);
    if (first) {
      first.expect = first.expect === undefined || m.expect === undefined
        ? undefined
        : first.expect + m.expect;
    } else {
      placed.set(m.key, { ...m, start: m.plainStart, end: m.plainEnd });
    }
  }
  return [...placed.values()];
}

/** A stale child invalidates its whole enclosing block, including repeated sibling text. */
export function plainMarksHold(text: string, marks: readonly EditTextMark[]): boolean {
  return marksHold(plainMarks(marks), () => text);
}

/**
 * Pure semantic renderer for `quire-core`'s `Inline[]` AST inside Text view.
 * Renders real typography (strong, emphasis, super/subscript, line breaks, native ruby,
 * quiet inline footnote chips, and exact inline review marks) without WYSIWYG or `contentEditable`.
 */
export function InlineRuns({
  inlines,
  fallbackText,
  footnoteLabel,
  marks,
  showAfter = false,
  onClickMark,
}: InlineRunsProps) {
  if (!inlines || inlines.length === 0) {
    if (!marks?.length) return fallbackText;
    const placed = plainMarks(marks);
    const plainSpans: TextMarkSpan[] = marksHold(placed, () => fallbackText)
      ? placed.map((m) => ({
          key: m.key,
          start: m.start,
          end: m.end,
          current: m.current,
          skipped: m.skipped,
          after: showAfter ? m.after : undefined,
          continuation: m.continuation,
        }))
      : [];
    return <>{renderMarkedText(fallbackText, plainSpans, 'fb', onClickMark)}</>;
  }

  // Group AST-addressed marks by leaf path (`"0.2.1"`).
  const leafMarks = (marks ?? []).filter((m) => m.leaf && m.leaf.length > 0);
  const fresh = marksHold(leafMarks, (m) => leafText(inlines, m.leaf!));
  const byPath = new Map<string, TextMarkSpan[]>();
  for (const m of fresh ? leafMarks : []) {
    const pathKey = m.leaf!.join('.');
    const list = byPath.get(pathKey) ?? [];
    list.push({
      key: m.key,
      start: m.start,
      end: m.end,
      current: m.current,
      skipped: m.skipped,
      after: showAfter ? m.after : undefined,
      continuation: m.continuation,
    });
    byPath.set(pathKey, list);
  }

  return <>{renderInlineList(inlines, footnoteLabel, 'r', [], byPath, onClickMark)}</>;
}

function renderInlineList(
  inlines: readonly Inline[],
  footnoteLabel: string,
  keyPrefix: string,
  path: readonly number[],
  byPath: ReadonlyMap<string, TextMarkSpan[]>,
  onClickMark?: (key: string) => void,
) {
  return inlines.map((node, i) => {
    const key = `${keyPrefix}-${i}`;
    const nodePath = [...path, i];
    const leafSpans = byPath.get(nodePath.join('.')) ?? [];

    switch (node.type) {
      case 'text':
        return (
          <Fragment key={key}>
            {renderMarkedText(node.data, leafSpans, key, onClickMark)}
          </Fragment>
        );
      case 'strong':
        return (
          <strong key={key}>
            {renderInlineList(node.data, footnoteLabel, `${key}-b`, nodePath, byPath, onClickMark)}
          </strong>
        );
      case 'emphasis':
        return (
          <em key={key}>
            {renderInlineList(node.data, footnoteLabel, `${key}-i`, nodePath, byPath, onClickMark)}
          </em>
        );
      case 'superscript':
        return (
          <sup key={key}>
            {renderMarkedText(node.data, leafSpans, key, onClickMark)}
          </sup>
        );
      case 'subscript':
        return (
          <sub key={key}>
            {renderMarkedText(node.data, leafSpans, key, onClickMark)}
          </sub>
        );
      case 'line_break':
        return (
          <Fragment key={key}>
            <span className={styles.inlineLineBreak} aria-hidden="true">
              ↵
            </span>
            <br />
          </Fragment>
        );
      case 'ruby':
        return (
          <ruby key={key} className={styles.inlineRuby}>
            {renderMarkedText(node.data.base, leafSpans, key, onClickMark)}
            <rp>(</rp>
            <rt>{node.data.annotation}</rt>
            <rp>)</rp>
          </ruby>
        );
      case 'footnote':
        return (
          <span
            key={key}
            className={styles.inlineFootnote}
            data-testid="inline-footnote"
          >
            <span className={styles.inlineFootnoteBadge}>{footnoteLabel}</span>
            <span className={styles.inlineFootnoteText}>
              {renderInlineList(node.data, footnoteLabel, `${key}-fn`, nodePath, byPath, onClickMark)}
            </span>
          </span>
        );
    }
  });
}
