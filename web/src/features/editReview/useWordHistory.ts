import { useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudioStoreApi } from '@/state/studioStore';
import type { EditToolState } from '@/state/store/types';

type HiddenWord = EditToolState['wordSkips'][number];

/** Hide is local to the review. Only a hide made since the last book edit precedes book Undo. */
export function useWordHistory() {
  const store = useStudioStoreApi();
  const { t } = useI18n();
  const undone = useRef<HiddenWord[]>([]);

  const restore = (hidden: HiddenWord) => {
    const { editTool, patchEditTool } = store.getState();
    // A notice may outlive Show hidden, another hide of the same spelling or even this book.
    if (!editTool.wordSkips.includes(hidden)) return;
    undone.current.push(hidden);
    patchEditTool({
      wordSkips: editTool.wordSkips.filter((entry) => entry !== hidden),
      wordSelectedKey: hidden.key, wordGroupIndex: hidden.rank, wordOccurrenceIndex: hidden.occurrence,
    });
  };
  const hide = (key: string, word: string, version: number) => {
    const { structure, editTool, patchEditTool, pushToast } = store.getState();
    if (version !== structure?.state_version || key !== editTool.wordSelectedKey) return;
    const hidden = { key, version, rank: editTool.wordGroupIndex, occurrence: editTool.wordOccurrenceIndex };
    undone.current = [];
    patchEditTool({ wordSkips: [...editTool.wordSkips, hidden] });
    pushToast('neutral', t('words.hidden', { word }), { label: t('topbar.undo'), onClick: () => restore(hidden) });
  };
  const history = (forward: boolean) => {
    const { editTool, structure, patchEditTool, undo, redo } = store.getState();
    const hidden = (forward ? undone.current : editTool.wordSkips).at(-1);
    if (hidden && hidden.version === structure?.state_version) {
      if (forward) {
        undone.current.pop();
        patchEditTool({ wordSkips: [...editTool.wordSkips, hidden] });
      } else {
        restore(hidden);
      }
      return;
    }
    undone.current = [];
    void (forward ? redo() : undo());
  };
  const showHidden = () => {
    undone.current = [];
    store.getState().patchEditTool({ wordSkips: [] });
  };
  return { history, hide, showHidden };
}
