import { useCallback, useMemo, useRef } from 'react';
import { flushSync } from 'react-dom';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { modalDialogOpen } from '@/ui';
import { SAMPLE_MANIFEST as sample } from './manifest';
import { firstChapterId, paragraphPhase, type ParagraphPhase } from './steps';

export type ParagraphPractice = ReturnType<typeof useParagraphPractice>;

/** The lesson owns one paragraph. Opening the guide on another step never activates an editor. */
export function useParagraphPractice(active: boolean) {
  const store = useStudioStoreApi();
  const { phase, key, visit } = useStudioShallow((s) => {
    const phase: ParagraphPhase = active && s.tutorialBookOpen && s.canvasView === 'edit'
      ? paragraphPhase(s, sample)
      : 'open';
    const key = phase === 'open' || phase === 'undo' || phase === 'saved'
      ? null
      : `${firstChapterId(s)}:${sample.targets.markerBlock}`;
    return { phase, key, visit: key && `${s.projectGen}:${s.tutorialRunId}:${s.tutorialStep}` };
  });

  const editor = useRef<HTMLTextAreaElement | null>(null);
  const selectMarker = useCallback(() => {
    const field = editor.current;
    if (!field || field.value !== sample.markerParagraph || modalDialogOpen()) return;
    const target = `${sample.markerText} `;
    const start = field.value.indexOf(target);
    if (start < 0) return;
    field.focus({ preventScroll: true });
    field.setSelectionRange(start, start + target.length);
  }, []);

  // The editor can mount after the guide. Keep its ref stable while typing, including on Undo.
  const inputRef = useCallback((field: HTMLTextAreaElement | null) => {
    editor.current = field;
    if (field) selectMarker();
  }, [selectMarker]);

  const restore = useCallback(() => {
    const s = store.getState();
    if (!key || !s.tutorialBookOpen || s.canvasView !== 'edit' || s.openingProject || s.textRewrite ||
        visit !== `${s.projectGen}:${s.tutorialRunId}:${s.tutorialStep}` ||
        key !== `${firstChapterId(s)}:${sample.targets.markerBlock}` ||
        paragraphPhase(s, sample) !== 'wrong') return;
    const saved = s.activeChapter?.blocks.find((block) => block.index === sample.targets.markerBlock);
    // Recovery from a saved mistake is an editable draft. Only the learner's Save writes the book.
    flushSync(() => s.setTextDraft(key, saved?.text === sample.markerParagraph
      ? null
      : { value: sample.markerParagraph, format: 'plain' }));
    selectMarker();
  }, [key, selectMarker, store, visit]);

  return useMemo(() => ({ phase, key, restore, selectMarker, inputRef }),
    [phase, key, restore, selectMarker, inputRef]);
}
