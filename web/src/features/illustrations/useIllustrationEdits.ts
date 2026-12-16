import { useEffect, useMemo, useSyncExternalStore } from 'react';
import type { ImageSpecPatch } from '@/client/types';
import { useStudioStoreApi } from '@/state/studioStore';

const KEY_DEBOUNCE_MS = 250;
const hasFields = (patch: ImageSpecPatch) => Object.keys(patch).length > 0;

/**
 * A buffer belongs to one illustration. Save and re-read one change at a time so an older
 * reply cannot overwrite a newer one. Pointer motion stays separate from submitted values:
 * a reply during a drag must never move the handle under the pointer.
 */
function createEdits(save: (patch: ImageSpecPatch) => Promise<boolean>) {
  let pointer: ImageSpecPatch = {};
  let waiting: ImageSpecPatch = {};
  let submitted: ImageSpecPatch = {};
  let snapshot: ImageSpecPatch = {};
  let timer: number | undefined;
  let drain: Promise<boolean> | undefined;
  let tail: Promise<boolean> | undefined;
  const listeners = new Set<() => void>();
  const publish = () => {
    snapshot = { ...submitted, ...waiting, ...pointer };
    for (const notify of listeners) notify();
  };

  // A batch, caption or reset may also change the selected image. Keep them in
  // the same order as frame adjustments and guard navigation until they finish.
  const run = (change: () => Promise<boolean>) => {
    const job = tail ? tail.then(change) : change();
    tail = job;
    const release = () => { if (tail === job) tail = undefined; };
    void job.then(release, release);
    return job;
  };
  const write = (patch: ImageSpecPatch) => run(() => save(patch));

  const stopTimer = () => {
    window.clearTimeout(timer);
    timer = undefined;
  };

  const send = async () => {
    while (hasFields(waiting)) {
      stopTimer();
      submitted = waiting;
      waiting = {};
      const ok = await write(submitted);
      if (!ok) {
        stopTimer();
        waiting = { ...submitted, ...waiting };
      }
      submitted = {};
      publish();
      if (!ok) return false;
    }
    return true;
  };

  const flush = (): Promise<boolean> => {
    stopTimer();
    if (drain) return drain;
    if (!hasFields(waiting)) return tail ?? Promise.resolve(true);
    drain = send().finally(() => { drain = undefined; });
    return drain;
  };

  const enqueue = (patch: ImageSpecPatch) => {
    for (const field of Object.keys(patch) as (keyof ImageSpecPatch)[]) delete pointer[field];
    waiting = { ...waiting, ...patch };
    publish();
  };

  return {
    subscribe(notify: () => void) {
      listeners.add(notify);
      return () => { listeners.delete(notify); };
    },
    snapshot: () => snapshot,
    currentWrite: () => tail,
    pending: () => Boolean(tail || drain || hasFields(snapshot)),
    draft(patch: ImageSpecPatch) {
      pointer = { ...pointer, ...patch };
      publish();
    },
    cancelWidth() {
      delete pointer.width_percent;
      publish();
    },
    cancelCrop() {
      delete pointer.zoom;
      delete pointer.offset_x;
      delete pointer.offset_y;
      publish();
    },
    commit(patch: ImageSpecPatch) {
      enqueue(patch);
      return flush();
    },
    step(patch: ImageSpecPatch) {
      stopTimer();
      enqueue(patch);
      timer = window.setTimeout(() => void flush(), KEY_DEBOUNCE_MS);
    },
    onLeave() {
      if (timer !== undefined) void flush();
    },
    write,
    run,
    flush,
  };
}

export function useIllustrationEdits(assetId: string | null, projectGen: number, volumeId: number) {
  const store = useStudioStoreApi();
  const edits = useMemo(() => {
    const buffer = createEdits((patch) => {
      const state = store.getState();
      if (!assetId || state.projectGen !== projectGen || state.activeVolumeId !== volumeId) {
        return Promise.resolve(false);
      }
      return state.configureImage(assetId, patch);
    });
    return {
      ...buffer,
      saveCaption: (id: string, patch: ImageSpecPatch) =>
        id === assetId ? buffer.write(patch) : Promise.resolve(false),
    };
  }, [assetId, projectGen, volumeId, store]);

  const drafts = useSyncExternalStore(edits.subscribe, edits.snapshot);
  useEffect(() => edits.onLeave, [edits]);
  return { drafts, edits };
}
