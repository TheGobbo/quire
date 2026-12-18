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
const OUTSIDE_WIDTH = 150;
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

/** Measures the stage around a page mark and places its note, again whenever the stage resizes. */
function usePagePlace(mark: RefObject<HTMLElement | null>, note: RefObject<HTMLElement | null>): NotePlace {
  const [place, setPlace] = useState<NotePlace>('below');
  useLayoutEffect(() => {
    const markEl = mark.current;
    const slot = markEl?.closest<HTMLElement>('[data-page-side]');
    if (!markEl || !slot) return;
    const measure = () => {
      const port = visibleScrollport(slot);
      if (!port) return;
      const page = slot.getBoundingClientRect();
      const box = markEl.getBoundingClientRect();
      const side = slot.dataset.pageSide === 'left' ? 'left' : 'right';
      setPlace(notePlace({
        side,
        outside: side === 'left' ? page.left - port.left : port.right - page.right,
        below: port.bottom - STAGE_PAD.bottom - box.bottom,
        above: box.top - port.top,
        noteHeight: note.current?.offsetHeight ?? 0,
      }));
    };
    measure();
    // A new fit resizes the page; a resized window can change the room beside it alone.
    window.addEventListener('resize', measure);
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
    observer?.observe(slot);
    return () => {
      window.removeEventListener('resize', measure);
      observer?.disconnect();
    };
  }, [mark, note]);
  return place;
}

const NOTE: Record<Exclude<ChangeCue['kind'], 'short_page' | 'ending_moved'>, { text: MessageKey; tip: MessageKey }> = {
  quotes: { text: 'tutorial.cue.quotes', tip: 'tutorial.cue.quotesTip' },
  folio: { text: 'tutorial.cue.folio', tip: 'tutorial.cue.folioTip' },
  widow: { text: 'tutorial.cue.widow', tip: 'tutorial.cue.widowTip' },
  orphan: { text: 'tutorial.cue.orphan', tip: 'tutorial.cue.orphanTip' },
};

/** What the note says about a cue, and the longer reason its Info tip gives, if any. */
function useNoteText(cue: ChangeCue): { text: string; tip?: string } {
  const { t, tp } = useI18n();
  const lines = cue.facts?.lines ?? 0;
  switch (cue.kind) {
    case 'short_page':
      return { text: tp('inspector.trailingLines', lines, { lines, page: 'page' in cue.anchor ? cue.anchor.page : 0 }) };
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

type PageCue = ChangeCue & { anchor: Extract<ChangeCue['anchor'], { page: number }> };

/** The short note beside a mark: what changed, its reason on hover, and a way to hide the mark. */
export function ChangeNote({ cue, place, compare, noteRef }: {
  cue: ChangeCue;
  place: NotePlace;
  compare?: NoteCompare;
  noteRef?: RefObject<HTMLDivElement | null>;
}) {
  const { t } = useI18n();
  const { dismiss } = useContext(ChangeCuesContext);
  const { text, tip } = useNoteText(cue);
  const hide = t('tutorial.cue.hide');
  return (
    <div ref={noteRef} className={styles.note} data-change-note="" data-place={place} role="status">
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
      <span className={styles.noteTools}>
        {tip && <QButton variant="ghost" size="xs" icon={<Info size={15} />} ariaLabel={tip} title={tip} />}
        <QButton variant="ghost" size="xs" icon={<X size={15} />} ariaLabel={hide} title={hide} onClick={() => dismiss(cue.key)} />
      </span>
    </div>
  );
}

function PageMark({ cue }: { cue: PageCue }) {
  const mark = useRef<HTMLSpanElement | null>(null);
  const note = useRef<HTMLDivElement | null>(null);
  const place = usePagePlace(mark, note);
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
      <ChangeNote cue={cue} place={place} noteRef={note} />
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
