import type { StoreApi } from 'zustand/vanilla';
import type { StudioStore } from '@/state/studioStore';

/** A dialog's explicit destination wins over both opener focus and automatic Find scrolling. */
export async function openTextCanvas(store: StoreApi<StudioStore>, nodeId: number, blockIndex?: number) {
  const { projectGen, patchEditTool, selectNode, jumpToBlock } = store.getState();
  patchEditTool({ findQuery: '' });
  if (blockIndex === undefined) await selectNode(nodeId, true);
  else await jumpToBlock(nodeId, blockIndex);
  requestAnimationFrame(() => {
    const now = store.getState();
    if (now.projectGen === projectGen && now.activeChapter?.node_id === nodeId &&
      now.canvasView === 'edit' && !now.activeModal) {
      document.querySelector<HTMLElement>('[data-text-canvas]')?.focus({ preventScroll: true });
    }
  });
}
