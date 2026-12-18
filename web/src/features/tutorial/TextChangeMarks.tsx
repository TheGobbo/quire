import { useContext, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { isInScrollport, scrollElementIntoContainer, visibleScrollport } from '@/ui';
import { ChangeCuesContext, ChangeNote, type NotePlace } from './ChangeMarks';
import type { ChangeCue } from './steps';
import styles from './ChangeMarks.module.css';

type BlockCue = ChangeCue & { anchor: Extract<ChangeCue['anchor'], { block: number }> };

/** The highlight that colours the changed glyphs of the live paragraph. */
const GLYPHS = 'quire-change-glyph';
const STRAIGHT = /["']/u;
/** Any typographic quotation mark, whichever pair the engine chose for the book's language. */
const curled = (glyph: string) => /\p{Quotation_Mark}/u.test(glyph) && !STRAIGHT.test(glyph);
/** The frame stands this far outside the paragraph, in px. */
const OUTSET = 4;

/**
 * A note under a paragraph taller than half the visible Text view would start out of sight, so
 * it goes over the paragraph instead.
 */
export function textNotePlace(paragraphHeight: number, viewHeight: number): NotePlace {
  return paragraphHeight > viewHeight / 2 ? 'above' : 'below';
}

interface Box {
  top: number;
  left: number;
  width: number;
  height: number;
}

/** The block's text as the Text view shows it, or the block itself while its editor is open. */
function findTarget(layer: HTMLElement, block: number): HTMLElement | null {
  const card = layer.parentElement?.querySelector<HTMLElement>(`[data-block-index="${block}"]`);
  return card?.querySelector<HTMLElement>('[data-block-prose]') ?? card ?? null;
}

/** Ranges over each quote glyph in `root`'s text. */
function glyphRanges(root: Node, glyph: (char: string) => boolean): Range[] {
  const ranges: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.textContent ?? '';
    for (let i = 0; i < text.length; i++) {
      if (!glyph(text[i])) continue;
      const range = document.createRange();
      range.setStart(node, i);
      range.setEnd(node, i + 1);
      ranges.push(range);
    }
  }
  return ranges;
}

/** The text as it read before, set in the paragraph's own type, with the straight quotes marked. */
function BeforeText({ text, font, box }: { text: string; font: CSSProperties; box: Box }) {
  return (
    <div className={styles.beforeText} style={{ ...font, ...box, minHeight: box.height, height: undefined }} data-change-before="">
      {text.split(/(["'])/u).map((part, i) => STRAIGHT.test(part)
        ? <mark key={i} className={styles.glyph}>{part}</mark>
        : part)}
    </div>
  );
}

function TextMark({ cue, layer }: { cue: BlockCue; layer: HTMLElement }) {
  const [before, setBefore] = useState(false);
  const [found, setFound] = useState<{ target: HTMLElement; box: Box; font: CSSProperties; place: NotePlace } | null>(null);
  const { block } = cue.anchor;

  // Follow the paragraph as the Text view lays it out, loads more blocks or opens its editor.
  useLayoutEffect(() => {
    let frame = 0;
    const measure = () => {
      frame = 0;
      const target = findTarget(layer, block);
      if (!target) {
        setFound(null);
        return;
      }
      // An open editor ends the comparison, so closing it shows the live paragraph, not a stale Before.
      if (!target.hasAttribute('data-block-prose')) setBefore(false);
      const base = layer.getBoundingClientRect();
      const rect = target.getBoundingClientRect();
      const box = { top: rect.top - base.top, left: rect.left - base.left, width: rect.width, height: rect.height };
      const style = getComputedStyle(target);
      const font: CSSProperties = {
        fontFamily: style.fontFamily, fontSize: style.fontSize, fontWeight: style.fontWeight, fontStyle: style.fontStyle,
        lineHeight: style.lineHeight, letterSpacing: style.letterSpacing, textAlign: style.textAlign as CSSProperties['textAlign'],
        padding: style.padding, direction: style.direction as CSSProperties['direction'],
      };
      const place = textNotePlace(rect.height, visibleScrollport(target)?.height ?? window.innerHeight);
      setFound((prev) => prev && prev.target === target && prev.place === place && prev.box.top === box.top &&
        prev.box.left === box.left && prev.box.width === box.width && prev.box.height === box.height
        ? prev : { target, box, font, place });
    };
    const later = () => {
      if (!frame) frame = requestAnimationFrame(measure);
    };
    measure();
    const column = layer.parentElement;
    const resize = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(later);
    if (column) resize?.observe(column);
    const mutation = new MutationObserver(later);
    if (column) mutation.observe(column, { childList: true, subtree: true });
    window.addEventListener('resize', later);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      resize?.disconnect();
      mutation.disconnect();
      window.removeEventListener('resize', later);
    };
  }, [layer, block]);

  // After: colour the curled quotes of the live paragraph, which stays editable. Where the
  // browser has no Custom Highlight API the frame alone marks the change.
  const target = found?.target;
  useLayoutEffect(() => {
    if (before || !target?.hasAttribute('data-block-prose') || typeof CSS === 'undefined' || !CSS.highlights) return;
    const paint = () => CSS.highlights.set(GLYPHS, new Highlight(...glyphRanges(target, curled)));
    paint();
    // A re-rendered run replaces the text nodes the ranges sit in.
    const mutation = new MutationObserver(paint);
    mutation.observe(target, { childList: true, characterData: true, subtree: true });
    return () => {
      mutation.disconnect();
      CSS.highlights.delete(GLYPHS);
    };
  }, [before, target]);

  // Bring the note into view once as it arrives: the review can leave the paragraph half
  // scrolled away. After that the learner scrolls freely.
  const note = useRef<HTMLDivElement | null>(null);
  const revealed = useRef(false);
  useLayoutEffect(() => {
    if (!found || revealed.current || !note.current) return;
    revealed.current = true;
    if (!isInScrollport(note.current)) scrollElementIntoContainer(note.current, { block: 'nearest' });
  }, [found]);

  if (!found) return null;
  const { box, font, place } = found;
  // An open editor shows the paragraph's source, so there is nothing to lay the Before text over.
  const comparable = !!cue.before && found.target.hasAttribute('data-block-prose');
  return (
    <>
      {before && comparable && <BeforeText text={cue.before!} font={font} box={box} />}
      <span
        className={styles.mark}
        data-change-cue={cue.key}
        data-change-kind={cue.kind}
        data-change-mode={cue.mode}
        data-compare=""
        style={{ top: box.top - OUTSET, left: box.left - OUTSET, width: box.width + OUTSET * 2, height: box.height + OUTSET * 2 }}
      >
        <ChangeNote cue={cue} place={place} noteRef={note} compare={comparable ? { before, setBefore } : undefined} />
      </span>
    </>
  );
}

/**
 * Marks each change cue on a paragraph of this chapter in the Text view, in a layer over the
 * column. It reads the paragraphs' layout and never touches the editor or the document.
 */
export function TextChangeMarks({ nodeId }: { nodeId: number }) {
  const { cues } = useContext(ChangeCuesContext);
  const [layer, setLayer] = useState<HTMLDivElement | null>(null);
  const mine = cues.filter((cue): cue is BlockCue => 'nodeId' in cue.anchor && cue.anchor.nodeId === nodeId);
  if (!mine.length) return null;
  return (
    <div ref={setLayer} className={styles.textLayer} data-change-layer="">
      {layer && mine.map((cue) => <TextMark key={cue.key} cue={cue} layer={layer} />)}
    </div>
  );
}
