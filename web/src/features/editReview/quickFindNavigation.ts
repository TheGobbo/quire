import { useEffect, useMemo, useState, type RefObject } from 'react';
import type { ChapterView } from '@/client/types';
import { containsBlock } from '@/state/store/chapterWindow';
import type { StudioActions } from '@/state/store/types';
import { scrollElementIntoContainer, useTrackedRect } from '@/ui';
import type { SampleOccurrenceItem } from './editReviewModel';

interface Position {
  block: number;
  offset: number;
}

export interface FindCursor {
  next: Position;
  stop: Position;
  wrapped: boolean;
}

function position(item: SampleOccurrenceItem) {
  const offset = item.marks[0]?.plainStart;
  return offset == null ? null : { block: item.blockIndex ?? -1, offset };
}

function before(a: Position, b: Position) {
  return a.block < b.block || (a.block === b.block && a.offset < b.offset);
}

// The core's plain offsets and JS lengths both use UTF-16. Skip the inserted
// span, then stop at the original starting point after wrapping once.
export function afterSingle(item: SampleOccurrenceItem, cursor?: FindCursor): FindCursor | undefined {
  const start = position(item);
  if (!start) return;
  const stop = cursor?.stop ?? start;
  const wrapped = before(start, stop);
  const shift = wrapped && start.block === stop.block ? item.after.length - item.before.length : 0;
  return {
    next: { block: start.block, offset: start.offset + item.after.length },
    stop: { block: stop.block, offset: stop.offset + shift },
    wrapped,
  };
}

export function nextOriginal(items: SampleOccurrenceItem[], cursor?: FindCursor) {
  if (!cursor) return items.length ? 0 : -1;
  const next = items.findIndex((item) => {
    const p = position(item);
    return p && !before(p, cursor.next) && (!cursor.wrapped || before(p, cursor.stop));
  });
  if (next !== -1 || cursor.wrapped) return next;
  const first = items.length && position(items[0]);
  return first && before(first, cursor.stop) ? 0 : -1;
}

function visible(mark: Element, wholeLine = false, lines = mark.getClientRects()) {
  // Test each wrapped line separately. A mark's bounding box can include blank space.
  for (const rect of lines) {
    const x = rect.left + rect.width / 2;
    const hit = (y: number) => mark.contains(document.elementFromPoint(x, y));
    if (hit(rect.top + rect.height / 2) && (!wholeLine || (hit(rect.top + 1) && hit(rect.bottom - 1)))) {
      return true;
    }
  }
  return false;
}

/** Reveal the exact inline hit once. Replacement typing changes the scan, not the target. */
export function useQuickFindTarget(
  stageRef: RefObject<HTMLDivElement | null>,
  chapter: ChapterView | null,
  search: object,
  version: number | undefined,
  current: SampleOccurrenceItem | null,
  ready: boolean,
  jumpToBlock: StudioActions['jumpToBlock'],
) {
  const [step, setStep] = useState(0);
  const key = current?.key;
  const target = useMemo(() => ({ search, version, key, step }), [search, version, key, step]);
  const [shown, setShown] = useState<typeof target>();
  const block = current?.blockIndex;
  const pending = ready && current !== null && target !== shown;
  const missing = chapter && block != null && !containsBlock(chapter, block);

  useEffect(() => {
    if (!pending || !missing || !chapter || block == null) return;
    let cancelled = false;
    void jumpToBlock(chapter.node_id, block, () => !cancelled);
    return () => { cancelled = true; };
  }, [block, chapter, jumpToBlock, missing, pending, target]);

  const mark = () => stageRef.current?.parentElement?.querySelector<HTMLElement>(
    `mark[data-ed-mark-key="${key}"][aria-current=true]`,
  ) ?? null;
  // Watch only until the mark is visible. A busy overlay or inline editor can outlive the scan.
  useTrackedRect(pending && !missing && key ? key : null, mark, {
    measure: () => null,
    onResolve(el) {
      const lines = el.getClientRects();
      if (!visible(el, true, lines)) {
        // A title match sits in a heading: on the chapter's title slip inside the scrolled
        // manuscript, or in the pane header. Its own scroller brings the heading into view first.
        const heading = el.closest('h2');
        if (heading) scrollElementIntoContainer(heading, { behavior: 'instant' });
        scrollElementIntoContainer(el, {
          container: heading ?? stageRef.current, block: 'center', inline: 'nearest', behavior: 'instant',
          fallbackRect: lines[0],
        });
        // A line taller than the available space can still be reached.
        if (!visible(el)) return;
      }
      setShown(target);
    },
  });

  const advance = () => setStep((n) => n + 1);
  return {
    revealed: ready && shown === target,
    step: advance,
    confirm: () => {
      const el = mark();
      if (el && visible(el)) return true;
      // A later manual scroll or another editor action may have moved the match out of view.
      advance();
      return false;
    },
  };
}
