import { useCallback, useMemo, useRef } from 'react';
import { flushSync } from 'react-dom';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { modalDialogOpen } from '@/ui';
import { SAMPLE_MANIFEST, type SampleManifest } from './manifest';
import { firstChapterId, paragraphPhase, savedParagraphSound, type ParagraphPhase } from './steps';

/** Phases in which the lesson keeps the paragraph's editor open. */
const EDITING: ReadonlySet<ParagraphPhase> = new Set(['remove', 'wrong', 'save', 'saving']);

export type ParagraphPractice = ReturnType<typeof useParagraphPractice>;

/** The lesson owns one paragraph. Opening the guide on another step never activates an editor. */
export function useParagraphPractice(active: boolean, edition: SampleManifest | null = SAMPLE_MANIFEST) {
  const sample = edition ?? SAMPLE_MANIFEST;
  const store = useStudioStoreApi();
  const { phase, key, visit } = useStudioShallow((s) => {
    const phase: ParagraphPhase = active && s.tutorialBookOpen && s.canvasView === 'edit'
      ? paragraphPhase(s, sample)
      : 'open';
    const key = EDITING.has(phase) ? `${firstChapterId(s)}:${sample.targets.markerBlock}` : null;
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
  }, [sample]);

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
    const sound = s.activeChapter !== null && savedParagraphSound(s.activeChapter, sample);
    flushSync(() => {
      // A new draft inherits the target of the one it replaces, so drop a misplaced draft first.
      s.setTextDraft(key, null);
      // Recovery from a saved mistake is an editable draft. Only the learner's Apply writes the book.
      if (!sound) {
        const value = edition?.markerParagraph ?? sample.markerParagraph.replace(`${sample.markerText} `, '');
        s.setTextDraft(key, { value, format: 'plain' });
      }
    });
    selectMarker();
  }, [edition, key, sample, selectMarker, store, visit]);

  return useMemo(() => ({ phase, key, marker: edition?.markerText, restore, selectMarker, inputRef }),
    [phase, key, edition, restore, selectMarker, inputRef]);
}
