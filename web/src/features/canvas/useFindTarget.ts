import { useEffect, useMemo, useState, type RefObject } from 'react';
import type { ChapterView } from '@/client/types';
import { parseOccurrenceKey } from '@/features/editReview/editReviewModel';
import { containsBlock } from '@/state/store/chapterWindow';
import type { EditToolState } from '@/state/store/types';
import { useStudioShallow } from '@/state/studioStore';
import { scrollElementIntoContainer, useTrackedRect } from '@/ui';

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

/** Reveal an inline hit once per search or explicit step, then respect manual scrolling. */
export function useFindTarget(
  stageRef: RefObject<HTMLDivElement | null>,
  chapter: ChapterView | null,
  marks: EditToolState['activeChapterMarks'],
) {
  const { current, search, step, jumpToBlock } = useStudioShallow((s) => ({
    current: s.editTool.currentOccurrenceKey,
    search: s.editTool.findQuery,
    step: s.editTool.findStep,
    jumpToBlock: s.jumpToBlock,
  }));
  const version = chapter?.state_version;
  const target = useMemo(() => ({ search, version, current, step }), [search, version, current, step]);
  const [shown, setShown] = useState<typeof target>();
  const occurrence = current ? parseOccurrenceKey(current) : null;
  const block = occurrence?.block_index;
  const pending = target !== shown && occurrence !== null && occurrence.node_id === chapter?.node_id &&
    marks[block ?? 'title']?.some((m) => m.current && m.key === current);
  const missing = chapter && block != null && !containsBlock(chapter, block);

  useEffect(() => {
    if (!pending || !missing || !chapter || block == null) return;
    let cancelled = false;
    void jumpToBlock(chapter.node_id, block, () => !cancelled);
    return () => { cancelled = true; };
  }, [block, chapter, jumpToBlock, missing, pending, target]);

  const mark = () => stageRef.current?.parentElement?.querySelector<HTMLElement>(
    `mark[data-ed-mark-key="${current}"][aria-current=true]`,
  ) ?? null;
  // Watch only until the mark is visible. A busy overlay or inline editor can outlive the scan.
  useTrackedRect(pending && !missing ? current : null, mark, {
    measure: () => null,
    onResolve(el) {
      const lines = el.getClientRects();
      if (!visible(el, true, lines)) {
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
}
