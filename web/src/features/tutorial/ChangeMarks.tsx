import { createContext, useContext, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { STAGE_PAD } from '@/features/canvas/canvasHooks';
import { useI18n, type MessageKey } from '@/i18n';
import { QButton, QSegmentedControl, visibleScrollport } from '@/ui';
import { Info, X } from '@/ui/icons';
import type { ChangeCue } from './steps';
import styles from './ChangeMarks.module.css';

/** The tutorial's shown change cues, and how the learner hides one. */
export interface ChangeCuesValue {
  cues: readonly ChangeCue[];
  dismiss: (key: string) => void;
}

/** No cue to show: the value outside a running tutorial and whenever a step shows none. */
export const NO_CHANGE_CUES: ChangeCuesValue = { cues: [], dismiss: () => {} };

/**
 * Outside a running tutorial this holds one constant empty value, so the canvas pages and the
 * Text view that read it never render for it.
 */
export const ChangeCuesContext = createContext<ChangeCuesValue>(NO_CHANGE_CUES);

/** Where a note sits next to its mark: outside the page on its outer side, or under or over the mark. */
export type NotePlace = 'outside-left' | 'outside-right' | 'below' | 'above';

/** The note's width beside a page and its gap to the mark, as `ChangeMarks.module.css` sets them. */
const OUTSIDE_WIDTH = 180;
const GAP = 10;
/** A mark stands this far outside the measured box, in px, so a folio's few glyphs sit inside it. */
const OUTSET = 3;

/**
 * The note goes outside the page on its outer side when the stage has room there. Otherwise it
 * goes under the mark, or over it when the space under it (above the canvas pill) is smaller.
 */
export function notePlace(room: {
  side: 'left' | 'right';
  outside: number;
  below: number;
  above: number;
  noteHeight: number;
}): NotePlace {
  if (room.outside >= OUTSIDE_WIDTH + GAP) return room.side === 'left' ? 'outside-left' : 'outside-right';
  return room.below >= room.noteHeight + GAP || room.below >= room.above ? 'below' : 'above';
}

/** The least gap, in px, between a note and the edge of the stage it is kept inside. */
const EDGE = 4;

/**
 * The shift that brings a note's box inside the stage, `margin` px from its edges. A box larger
 * than the stage keeps its start in view, where its text begins.
 */
export function clampNote(
  box: { left: number; top: number; width: number; height: number },
  port: { left: number; top: number; right: number; bottom: number },
  margin = EDGE,
): { dx: number; dy: number } {
  const shift = (start: number, size: number, min: number, max: number) => {
    if (start < min + margin) return min + margin - start;
    if (start + size > max - margin) return Math.max(max - margin - size, min + margin) - start;
    return 0;
  };
  return {
    dx: shift(box.left, box.width, port.left, port.right),
    dy: shift(box.top, box.height, port.top, port.bottom),
  };
}

interface PagePlace {
  place: NotePlace;
  dx: number;
  dy: number;
}

/** Rounds a clamp shift away from zero so subpixel edges never overshoot the scrollport. */
function roundOut(n: number): number {
  if (n === 0) return 0;
  return n < 0 ? Math.floor(n) : Math.ceil(n);
}

/** Nearest clipping/scrolling ancestor around a page slot (typically the canvas stage). */
function findClipAncestor(el: Element): HTMLElement | null {
  for (
    let cur = el.parentElement;
    cur && cur !== document.body && cur !== document.documentElement;
    cur = cur.parentElement
  ) {
    const style = window.getComputedStyle(cur);
    if (
      style.overflowX === 'auto' || style.overflowX === 'scroll' || style.overflowX === 'hidden' || style.overflowX === 'clip' ||
      style.overflowY === 'auto' || style.overflowY === 'scroll' || style.overflowY === 'hidden' || style.overflowY === 'clip'
    ) {
      return cur;
    }
  }
  return null;
}

/**
 * Measures the stage around a page mark and places its note, then shifts the note inside the
 * visible stage, above the canvas pill. It measures again whenever the stage resizes or scrolls.
 */
function usePagePlace(mark: RefObject<HTMLElement | null>, note: RefObject<HTMLElement | null>): PagePlace {
  const [placed, setPlaced] = useState<PagePlace>({ place: 'below', dx: 0, dy: 0 });
  // The placement on screen, read by the listeners, which stay subscribed while the note moves.
  const shown = useRef(placed);
  const measureNow = useRef<(() => void) | null>(null);
  // Allow one synchronous settle pass after a shift clears any mount-time scrollbar before paint.
  const settlePass = useRef(0);
  useLayoutEffect(() => {
    shown.current = placed;
  });
  useLayoutEffect(() => {
    const markEl = mark.current;
    const slot = markEl?.closest<HTMLElement>('[data-page-side]');
    if (!markEl || !slot) return;
    const measure = () => {
      const port = visibleScrollport(slot);
      if (!port) return;
      const { place, dx, dy } = shown.current;
      const page = slot.getBoundingClientRect();
      const box = markEl.getBoundingClientRect();
      const side = slot.dataset.pageSide === 'left' ? 'left' : 'right';
      const next = notePlace({
        side,
        outside: side === 'left' ? page.left - port.left : port.right - page.right,
        below: port.bottom - STAGE_PAD.bottom - box.bottom,
        above: box.top - port.top,
        noteHeight: note.current?.offsetHeight ?? 0,
      });
      // A new place renders first; the effect below then measures again and shifts the note there.
      if (next !== place) {
        settlePass.current = 0;
        setPlaced({ place: next, dx: 0, dy: 0 });
        return;
      }
      const noteEl = note.current;
      const markShown = box.bottom > port.top && box.top < port.bottom && box.right > port.left && box.left < port.right;
      let shift = { dx: 0, dy: 0 };
      if (noteEl && markShown) {
        const now = noteEl.getBoundingClientRect();
        shift = clampNote(
          { left: now.left - dx, top: now.top - dy, width: now.width, height: now.height },
          { left: port.left, top: port.top, right: port.right, bottom: port.bottom - STAGE_PAD.bottom },
        );
        shift = { dx: roundOut(shift.dx), dy: roundOut(shift.dy) };
      }
      if (shift.dx !== dx || shift.dy !== dy) setPlaced({ place, ...shift });
    };
    measureNow.current = measure;
    settlePass.current = 0;
    measure();
    let frame = 0;
    const later = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        settlePass.current = 0;
        measure();
      });
    };
    // A new fit resizes the page; a resized window or stage can change the room beside it alone;
    // a scrolled stage moves the edge the note is kept inside.
    window.addEventListener('resize', later);
    document.addEventListener('scroll', later, true);
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(later);
    observer?.observe(slot);
    const clip = findClipAncestor(slot);
    if (clip) observer?.observe(clip);
    if (note.current) observer?.observe(note.current);
    return () => {
      measureNow.current = null;
      cancelAnimationFrame(frame);
      window.removeEventListener('resize', later);
      document.removeEventListener('scroll', later, true);
      observer?.disconnect();
    };
  }, [mark, note]);
  // Re-measure after switching sides or settling an initial shift before first paint (capped at
  // 2 passes so a shift that clears a temporary layout scrollbar converges without flashing).
  useLayoutEffect(() => {
    if (settlePass.current >= 2) return;
    settlePass.current += 1;
    measureNow.current?.();
  }, [placed.place, placed.dx, placed.dy]);
  return placed;
}

const NOTE: Record<Exclude<ChangeCue['kind'], 'short_page' | 'ending_moved'>, { text: MessageKey; tip: MessageKey }> = {
  quotes: { text: 'tutorial.cue.quotes', tip: 'tutorial.cue.quotesTip' },
  folio: { text: 'tutorial.cue.folio', tip: 'tutorial.cue.folioTip' },
  widow: { text: 'tutorial.cue.widow', tip: 'tutorial.cue.widowTip' },
  orphan: { text: 'tutorial.cue.orphan', tip: 'tutorial.cue.orphanTip' },
};

type Translate = Pick<ReturnType<typeof useI18n>, 't' | 'tp'>;

/** What the note says about a cue, and the longer reason its Info tip gives, if any. */
function useNoteText(cue: ChangeCue): { text: string; tip?: string } {
  return noteText(cue, useI18n());
}

function noteText(cue: ChangeCue, { t, tp }: Translate): { text: string; tip?: string } {
  const lines = cue.facts?.lines ?? 0;
  switch (cue.kind) {
    case 'short_page':
      return { text: tp('tutorial.cue.shortPage', lines), tip: t('tutorial.cue.shortPageTip') };
    case 'ending_moved':
      // A blank old page keeps the mark on the lines that left it; the tip says why it stays blank.
      return cue.mode === 'gone'
        ? { text: tp('tutorial.cue.linesGone', lines, { to: cue.facts?.to ?? 0 }), tip: t('tutorial.endings.blankTip') }
        : { text: t('tutorial.endings.moved', { chapter: t('tutorial.literal', { text: cue.chapter ?? '' }), to: cue.facts?.to ?? 0 }) };
    default:
      return { text: t(NOTE[cue.kind].text), tip: t(NOTE[cue.kind].tip) };
  }
}

/** A Before / After switch for a note whose change can be compared. */
export interface NoteCompare {
  before: boolean;
  setBefore: (before: boolean) => void;
}

/** The guide's controls to land on, in order: its Next, its Skip, its title. */
const GUIDE_FOCUS = ['[data-tutorial-target="next"]', '[data-tutorial-target="skip"]', '[data-tutorial-title]'];

/** A control focus can land on: shown, and not turned off (the guide's Next is while the book changes). */
const reachable = (el: HTMLElement) =>
  !el.closest('[inert], [hidden]') && !el.matches(':disabled, [aria-disabled="true"]');

/**
 * Hiding a note removes its focused control with it, so focus moves on first: to another note's
 * hide button, else to the guide's Next, Skip or title. With no guide on screen it stays on the
 * page or the Text view column the mark was on, never on the body.
 */
function focusAfterHide(tools: HTMLElement | null) {
  if (!tools?.contains(document.activeElement)) return;
  const others = [...document.querySelectorAll<HTMLElement>('[data-change-tools] > :last-child')]
    .filter((el) => !tools.contains(el) && reachable(el));
  const guide = GUIDE_FOCUS.flatMap((selector) => [...document.querySelectorAll<HTMLElement>(selector)].filter(reachable));
  const next = others[0] ?? guide[0];
  if (next) {
    next.focus();
    return;
  }
  const place = tools.closest<HTMLElement>('[data-canvas-page]') ?? tools.closest<HTMLElement>('[data-change-layer]')?.parentElement;
  if (!place) return;
  if (!place.hasAttribute('tabindex')) place.tabIndex = -1;
  place.focus({ preventScroll: true });
}

/**
 * Says each note once per visit as its cue arrives, through one live region that stays mounted.
 * A note inserted with its text already in it is often not read, and would read its controls too.
 */
export function ChangeAnnouncer({ visit }: { visit: string }) {
  const i18n = useI18n();
  const { cues } = useContext(ChangeCuesContext);
  const said = useRef({ visit, keys: new Set<string>() });
  const region = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    const el = region.current;
    if (!el) return;
    // A new visit empties the region at once, so no words from the last visit stay in it.
    if (said.current.visit !== visit) {
      said.current = { visit, keys: new Set() };
      el.textContent = '';
    }
    const fresh = cues.filter((cue) => !said.current.keys.has(cue.key));
    if (!fresh.length) return;
    // The region speaks when its content changes. Screen readers merge an empty and a refill
    // that land in one rendering frame, and an update that starts from a click or a microtask can
    // share its first frame with the empty. So the region is emptied now and filled in the frame
    // after the next one: the same words on a new visit are said again. A cue counts as said
    // only once its words are in the region.
    el.textContent = '';
    const text = fresh.map((cue) => noteText(cue, i18n).text).join(' ');
    let inner = 0;
    const outer = requestAnimationFrame(() => {
      inner = requestAnimationFrame(() => {
        for (const cue of fresh) said.current.keys.add(cue.key);
        el.textContent = text;
      });
    });
    return () => {
      cancelAnimationFrame(outer);
      cancelAnimationFrame(inner);
    };
  }, [cues, visit, i18n]);
  return <div ref={region} className="q-sr-only" aria-live="polite" data-testid="tutorial-change-announcer" />;
}

type PageCue = ChangeCue & { anchor: Extract<ChangeCue['anchor'], { page: number }> };

/** The short note beside a mark: what changed, its reason on hover, and a way to hide the mark. */
export function ChangeNote({ cue, place, shift, compare, noteRef }: {
  cue: ChangeCue;
  place: NotePlace;
  /** Moves the note by this many px from its place, to keep it inside the stage. */
  shift?: { dx: number; dy: number };
  compare?: NoteCompare;
  noteRef?: RefObject<HTMLDivElement | null>;
}) {
  const { t } = useI18n();
  const { dismiss } = useContext(ChangeCuesContext);
  const { text, tip } = useNoteText(cue);
  const hide = t('tutorial.cue.hide');
  const tools = useRef<HTMLSpanElement | null>(null);
  return (
    <div
      ref={noteRef}
      className={styles.note}
      data-change-note=""
      data-place={place}
      style={shift && (shift.dx || shift.dy) ? { transform: `translate(${shift.dx}px, ${shift.dy}px)` } : undefined}
    >
      <span className={styles.noteBody}>
        <span className={styles.noteText}>{text}</span>
        {compare && (
          <QSegmentedControl<'before' | 'after'>
            value={compare.before ? 'before' : 'after'}
            onChange={(value) => compare.setBefore(value === 'before')}
            ariaLabel={t('tutorial.cue.compare')}
            options={[
              { value: 'before', label: t('tutorial.cue.before') },
              { value: 'after', label: t('tutorial.cue.after') },
            ]}
          />
        )}
      </span>
      <span ref={tools} className={styles.noteTools} data-change-tools="">
        {tip && <QButton variant="ghost" size="xs" icon={<Info size={15} />} ariaLabel={tip} title={tip} />}
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={15} />}
          ariaLabel={hide}
          title={hide}
          onClick={() => {
            focusAfterHide(tools.current);
            dismiss(cue.key);
          }}
        />
      </span>
    </div>
  );
}

function PageMark({ cue }: { cue: PageCue }) {
  const mark = useRef<HTMLSpanElement | null>(null);
  const note = useRef<HTMLDivElement | null>(null);
  const { place, dx, dy } = usePagePlace(mark, note);
  const { bounds } = cue.anchor;
  return (
    <span
      ref={mark}
      className={styles.mark}
      data-change-cue={cue.key}
      data-change-kind={cue.kind}
      data-change-mode={cue.mode}
      data-change-page={bounds ? undefined : ''}
      style={bounds ? {
        left: `calc(${bounds.left * 100}% - ${OUTSET}px)`,
        top: `calc(${bounds.top * 100}% - ${OUTSET}px)`,
        width: `calc(${bounds.width * 100}% + ${OUTSET * 2}px)`,
        height: `calc(${bounds.height * 100}% + ${OUTSET * 2}px)`,
      } : { inset: 0 }}
    >
      <ChangeNote cue={cue} place={place} shift={{ dx, dy }} noteRef={note} />
    </span>
  );
}

/**
 * Marks each change cue printed on this page, with its note. The canvas mounts it as a page
 * overlay, which appears only once the page is painted, so a mark never sits on a blank or
 * stale page.
 */
export function ChangeMarks({ page }: { page: number }) {
  const { cues } = useContext(ChangeCuesContext);
  if (!cues.length) return null;
  return cues.map((cue) => 'page' in cue.anchor && cue.anchor.page === page
    ? <PageMark key={cue.key} cue={cue as PageCue} />
    : null);
}
