import type { ReactNode } from 'react';
import type { DiffRun, Inline } from '@/client/types';
import type { EditTextMark } from '@/state/store/types';
import styles from './TextEditView.module.css';

export interface InlineRunsProps {
  inlines?: readonly Inline[] | null;
  fallbackText: string;
  footnoteLabel: string;
  marks?: readonly EditTextMark[];
  /** Draws what each change leaves in place of the current text: the result of the changes. */
  showAfter?: boolean;
  onClickMark?: (key: string) => void;
}

/** A stretch of text drawn in one go, in the order the reader sees it. */
interface Piece {
  /**
   * The leaf whose formatting and reading the text has. Text that is plain in an emphasis, a note
   * or the whole run has the path of that one, which is `[]` for the run.
   */
  path: readonly number[];
  text: string;
  /** A line break, which reads as a space. */
  lineBreak?: boolean;
  /** Not the first stretch of its change, so more text of a ruby is another ruby. */
  again?: boolean;
  /** The change it belongs to. */
  mark?: EditTextMark;
  /** In After: text that a ticked change puts here, or text that one takes away. */
  shows?: 'result' | 'deleted';
  /** The note it is in. */
  note?: Inline;
  /** The mark has no edge on this side, see `openBetween`. */
  openStart?: boolean;
  openEnd?: boolean;
}

/** The text of a leaf as the core reads it, where a line break is a space. */
function textOf(leaf: Inline): string | null {
  switch (leaf.type) {
    case 'text':
    case 'superscript':
    case 'subscript':
      return leaf.data;
    case 'ruby':
      return leaf.data.base;
    case 'line_break':
      return ' ';
    default:
      return null;
  }
}

/** The text of the leaf at `path` (`[1, 0]` is the first run inside the second inline), if any. */
function leafText(inlines: readonly Inline[], path: readonly number[]): string | null {
  const [index, ...below] = path;
  const node = index === undefined ? undefined : inlines[index];
  if (!node) return null;
  if (!below.length) return textOf(node);
  return node.type === 'strong' || node.type === 'emphasis' || node.type === 'footnote'
    ? leafText(node.data, below)
    : null;
}

/** The space and brackets around a note, which a change that empties the note takes and no leaf holds. */
const NOTE_EDGE = /^[ [\]]*$/;

/**
 * Whether every change still finds its text at its marks. One stale mark means the block was
 * edited or applied since the scan, so none of its marks is drawn: a half-drawn change or a quote
 * curled the wrong way would read as the result.
 */
function marksHold(marks: readonly EditTextMark[], inlines: readonly Inline[]): boolean {
  /** What the marks of a change have yet to find of its text. */
  const left = new Map<string, string>();
  for (const m of marks) {
    const text = leafText(inlines, m.leaf ?? []);
    if (text === null || text.length < m.end) return false;
    const expect = left.get(m.key) ?? m.expect;
    if (expect === undefined) continue;
    const found = text.slice(m.start, m.end);
    const at = expect.indexOf(found);
    if (at < 0 || !NOTE_EDGE.test(expect.slice(0, at))) return false;
    left.set(m.key, expect.slice(at + found.length));
  }
  return [...left.values()].every((rest) => NOTE_EDGE.test(rest));
}

const plainLeaf = (text: string): Inline[] => [{ type: 'text', data: text }];

/** Plain text is one leaf, so a change has one mark there, whatever it crosses in the inlines. */
function plainMarks(marks: readonly EditTextMark[]): EditTextMark[] {
  const placed: EditTextMark[] = [];
  for (const m of marks) {
    if (m.continuation || m.plainStart == null || m.plainEnd == null) continue;
    placed.push({ ...m, leaf: [0], start: m.plainStart, end: m.plainEnd, runs: undefined });
  }
  return placed;
}

/** A stale child invalidates its whole enclosing block, including repeated sibling text. */
export function plainMarksHold(text: string, marks: readonly EditTextMark[]): boolean {
  return marksHold(plainMarks(marks), plainLeaf(text));
}

function inReadingOrder(a: EditTextMark, b: EditTextMark): number {
  return a.start - b.start || a.end - b.end;
}

/**
 * Blank lines at an edge of code go with the change that leaves them blank, and their text can be
 * all that another change has. That one shows it: an unticked change before the ticked one, and of
 * two unticked ones that with less text.
 */
function ownerFirst(a: EditTextMark, b: EditTextMark): number {
  return Number(b.skipped) - Number(a.skipped) || (a.expect ?? '').length - (b.expect ?? '').length;
}

/** Whether the marks of two pieces in a row have no edge between them. */
function openBetween(piece: Piece, next: Piece): boolean {
  if (piece.mark && piece.mark.key === next.mark?.key) return true;
  // The ring of the current change is wide enough to cover a letter that touches it. A space, the end
  // of a line, or the badge or padding of a note leaves room for it.
  if (!piece.mark?.current && !next.mark?.current) return false;
  if (piece.note !== next.note || (piece.lineBreak && piece.shows !== 'deleted')) return false;
  return (!!piece.mark || /\S$/.test(piece.text)) && (!!next.mark || /^\S/.test(next.text));
}

/**
 * The text of `inlines` cut where marks begin and end. In After, a change's result stands where
 * the change begins, and the rest of the text it takes the place of is left out. A deletion keeps
 * all of its text, to be drawn struck through, as does an unticked change whose text goes with it.
 */
function cutAtMarks(
  inlines: readonly Inline[],
  marks: readonly EditTextMark[],
  showAfter: boolean,
): Piece[] {
  const byLeaf = new Map<string, EditTextMark[]>();
  for (const m of marks) {
    const leaf = m.leaf!.join('.');
    const list = byLeaf.get(leaf);
    if (list) list.push(m);
    else byLeaf.set(leaf, [m]);
  }
  const pieces: Piece[] = [];
  let note: Inline | undefined;
  const add = (piece: Piece) => {
    piece.note = note;
    const before = pieces.at(-1);
    if (before && openBetween(before, piece)) before.openEnd = piece.openStart = true;
    pieces.push(piece);
  };
  const applies = (mark: EditTextMark) => showAfter && mark.after !== undefined && !mark.skipped;
  const cutLeaf = (leaf: Inline, path: number[], parent: number[]) => {
    // An empty note still draws its badge.
    const text = textOf(leaf) ?? '';
    const lineBreak = leaf.type === 'line_break';
    if (!text) add({ path, text });
    let at = 0;
    /** The changes that hold the text at `at`. */
    let holders: EditTextMark[] = [];
    const cutTo = (end: number) => {
      while (at < end) {
        holders = holders.filter((holder) => holder.end > at).sort(ownerFirst);
        const to = Math.min(end, ...holders.map((holder) => holder.end));
        const [mark] = holders;
        const taker = holders.find(applies);
        // A result stands in place of the text that is its change's alone.
        if (mark !== taker || !mark?.after) {
          add({ path, text: text.slice(at, to), lineBreak, mark, shows: taker && 'deleted' });
        }
        at = to;
      }
    };
    for (const mark of byLeaf.get(path.join('.'))?.sort(inReadingOrder) ?? []) {
      const { start, end, after, runs, continuation } = mark;
      const result = applies(mark) && after;
      // A match in the trimmed padding of a caption covers no text, but can put some at the edge.
      if (start === end && !(result && result.trim())) continue;
      cutTo(start);
      holders.push(mark);
      if (!result || continuation) continue;
      // Plain text takes the place of a line break.
      const put: readonly DiffRun[] = runs?.length ? runs : [{ path: lineBreak ? parent : path, text: result }];
      for (const [i, run] of put.entries()) {
        add({ path: run.path, text: run.text, lineBreak: run.line_break, again: i > 0, mark, shows: 'result' });
      }
    }
    cutTo(text.length);
  };
  const cutList = (list: readonly Inline[], parent: number[]) => {
    for (const [index, node] of list.entries()) {
      const path = [...parent, index];
      if ((node.type === 'strong' || node.type === 'emphasis' || node.type === 'footnote') && node.data.length) {
        const outer = note;
        if (node.type === 'footnote') note = node;
        cutList(node.data, path);
        note = outer;
      } else {
        cutLeaf(node, path, parent);
      }
    }
  };
  cutList(inlines, []);
  return pieces;
}

/**
 * One piece of a change. A deletion stays visible and clickable as its removed text struck through,
 * inside `<del>` so it is also read as removed.
 */
function ReviewMark({ piece, mark, onClickMark, children }: {
  piece: Piece;
  mark: EditTextMark;
  onClickMark?: (key: string) => void;
  children: ReactNode;
}) {
  const deleted = piece.shows === 'deleted';
  const cls = [
    styles.edHit,
    piece.openStart ? styles.edHitOpenStart : '',
    piece.openEnd ? styles.edHitOpenEnd : '',
    mark.current ? styles.edHitCurrent : '',
    mark.skipped ? styles.edHitSkipped : '',
    deleted ? styles.edHitDeleted : piece.shows ? styles.edHitResult : '',
  ]
    .filter(Boolean)
    .join(' ');
  return (
    <mark
      className={cls}
      data-ed-mark-key={mark.key}
      data-ed-result={piece.shows ? '' : undefined}
      data-ed-deleted={deleted ? '' : undefined}
      aria-current={mark.current ? 'true' : undefined}
      onClick={
        onClickMark
          ? (e) => {
              e.stopPropagation();
              onClickMark(mark.key);
            }
          : undefined
      }
    >
      {deleted ? <del>{children}</del> : children}
    </mark>
  );
}

function PieceText({ piece, onClickMark }: { piece: Piece; onClickMark?: (key: string) => void }) {
  const { text, lineBreak, mark, shows } = piece;
  const content = lineBreak ? (
    <span className={styles.inlineLineBreak} aria-hidden="true">
      ↵
    </span>
  ) : text;
  return (
    <>
      {mark ? <ReviewMark piece={piece} mark={mark} onClickMark={onClickMark}>{content}</ReviewMark> : content}
      {lineBreak && shows !== 'deleted' && <br />}
    </>
  );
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
  marks = [],
  showAfter = false,
  onClickMark,
}: InlineRunsProps) {
  const formatted = !!inlines?.length;
  const run = formatted ? inlines : plainLeaf(fallbackText);
  const placed = formatted ? marks.filter((m) => m.leaf?.length) : plainMarks(marks);
  const pieces = cutAtMarks(run, marksHold(placed, run) ? placed : [], showAfter);
  return <>{renderPieces(run, pieces, 0, footnoteLabel, onClickMark)}</>;
}

/** Draws `pieces`, whose paths all lead into `list` at `depth`. */
function renderPieces(
  list: readonly Inline[],
  pieces: readonly Piece[],
  depth: number,
  footnoteLabel: string,
  onClickMark?: (key: string) => void,
): ReactNode[] {
  const out: ReactNode[] = [];
  for (let i = 0; i < pieces.length;) {
    const key = i;
    const first = pieces[i]!;
    const index = first.path[depth];
    const node = index === undefined ? undefined : list[index];
    i += 1;
    if (!node || node.type === 'text' || node.type === 'line_break') {
      out.push(<PieceText key={key} piece={first} onClickMark={onClickMark} />);
      continue;
    }
    while (i < pieces.length && pieces[i]!.path[depth] === index && !(node.type === 'ruby' && pieces[i]!.again)) i += 1;
    const within = pieces.slice(key, i);
    const texts = () => within.map((piece, at) => <PieceText key={at} piece={piece} onClickMark={onClickMark} />);
    const children = (data: readonly Inline[]) => renderPieces(data, within, depth + 1, footnoteLabel, onClickMark);
    // A reading or a note goes with the last of the text it is for.
    const removed = within.every((piece) => piece.shows === 'deleted');

    switch (node.type) {
      case 'strong':
        out.push(<strong key={key}>{children(node.data)}</strong>);
        break;
      case 'emphasis':
        out.push(<em key={key}>{children(node.data)}</em>);
        break;
      case 'superscript':
        out.push(<sup key={key}>{texts()}</sup>);
        break;
      case 'subscript':
        out.push(<sub key={key}>{texts()}</sub>);
        break;
      case 'ruby':
        out.push(
          <ruby key={key} className={styles.inlineRuby}>
            {texts()}
            {!removed && (
              <>
                <rp>(</rp>
                <rt>{node.data.annotation}</rt>
                <rp>)</rp>
              </>
            )}
          </ruby>,
        );
        break;
      case 'footnote': {
        const badge = <span className={styles.inlineFootnoteBadge}>{footnoteLabel}</span>;
        out.push(
          <span
            key={key}
            className={styles.inlineFootnote}
            data-testid="inline-footnote"
            data-ed-deleted={removed ? '' : undefined}
          >
            {removed ? <del>{badge}</del> : badge}
            <span className={styles.inlineFootnoteText}>{children(node.data)}</span>
          </span>,
        );
        break;
      }
    }
  }
  return out;
}
