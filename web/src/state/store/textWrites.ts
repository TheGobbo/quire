import { QuireError, type ChapterView, type EditBlockResult, type QuireClient } from '@/client/types';
import { firstBlock, rereadChapter } from './chapterWindow';
import { STUDIO_READ_CHAPTER_OPTS } from './helpers';
import type { SliceSet, StoreGet, StudioActions, StudioRuntime, TextDraft } from './types';

type Write = Promise<EditBlockResult | null>;

/** A request can reach the engine even when its reply is lost or truncated. */
export function outcomeUnknown(error: unknown): boolean {
  if (error instanceof QuireError) {
    return error.code === 'network_error' || error.code === 'request_timeout' || error.code === 'internal';
  }
  const raw = error instanceof Error ? error.message : String(error);
  return error instanceof SyntaxError || error instanceof TypeError ||
    /^(?:Failed to fetch|NetworkError|Load failed)\b|^Failed to reach Local Native server|^HTTP 5\d\d\b/i.test(raw);
}

export function draftLostTarget(draft: TextDraft | undefined, chapter: ChapterView, index: number) {
  if (!draft?.target) return false;
  if (draft.target.count !== chapter.total_blocks || index >= chapter.total_blocks) return true;
  const block = chapter.blocks.find((b) => b.index === index);
  return block !== undefined && draft.target.kind !== block.kind;
}

/**
 * An alignment or deletion targets the displayed blocks. Unrelated edits can advance the
 * session version. Accept a newer version only if the chapter size and targets still match.
 */
export async function displayedVersion(
  client: QuireClient,
  chapter: ChapterView,
  indices: number[],
): Promise<number | null> {
  const live = indices.length === 1
    ? await client.readChapter(chapter.node_id, indices[0], 1, STUDIO_READ_CHAPTER_OPTS)
    : await rereadChapter(client, chapter.node_id, chapter);
  if (live.total_blocks !== chapter.total_blocks || live.state_version === undefined) return null;
  const targets = new Map(live.blocks.map((block) => [block.index, block]));
  for (const index of indices) {
    const visible = chapter.blocks[index - firstBlock(chapter)];
    if (visible?.index !== index || JSON.stringify(visible) !== JSON.stringify(targets.get(index))) {
      return null;
    }
  }
  return live.state_version;
}

/**
 * A paragraph save includes its conflict check and the chapter read that publishes the result.
 * Ordering only the engine writes would let an older read replace a newer sibling paragraph.
 * Keep typing available during saves. Freeze indices only while blocks can move or disappear.
 */
export function createTextWrites(set: SliceSet, get: StoreGet, rt: StudioRuntime) {
  let tail: { gen: number; job: Promise<unknown> } | undefined;
  const pending = new Map<string, { gen: number; job: Write }>();
  const current = (gen: number) => !rt.disposed && get().projectGen === gen;
  const blocked = (nodeId: number | undefined) => {
    const scope = get().textRewrite;
    return scope === 'all' || scope === nodeId;
  };

  function enqueue<T>(gen: number, run: () => Promise<T>): Promise<T | null> {
    const start = () => current(gen) ? run() : Promise.resolve(null);
    const job = tail?.gen === gen ? tail.job.then(start, start) : start();
    tail = { gen, job };
    const release = () => {
      if (tail?.job === job) tail = undefined;
    };
    void job.then(release, release);
    return job;
  }

  const order = (edit: StudioActions['editBlock']): StudioActions['editBlock'] =>
    (nodeId, index, patch) => {
      if (blocked(nodeId)) return Promise.resolve(null);
      const { projectGen: gen, savingText, textEditFormat } = get();
      const opts = typeof patch === 'string' ? { newText: patch } : patch;
      const run = () => edit(nodeId, index, patch);
      if (opts.newText === undefined) return enqueue(gen, run);

      const key = `${nodeId}:${index}`;
      const { activeChapter, textDrafts } = get();
      if (activeChapter?.node_id === nodeId && draftLostTarget(textDrafts[key], activeChapter, index)) {
        return Promise.resolve(null);
      }
      const draft: TextDraft = { value: opts.newText, format: opts.format ?? textEditFormat };
      const last = savingText[key];
      if (last?.value === draft.value && last.format === draft.format) return Promise.resolve(null);
      const prior = pending.get(key);
      set({ savingText: { ...savingText, [key]: draft } });
      const job = enqueue(gen, async () => {
        // A queued Save made before the user saw a conflict is never consent to overwrite.
        if (prior?.gen === gen && !(await prior.job)) return null;
        return current(gen) ? run() : null;
      });
      pending.set(key, { gen, job });
      const release = () => {
        if (pending.get(key)?.job !== job) return;
        pending.delete(key);
        if (!current(gen)) return;
        const next = { ...get().savingText };
        delete next[key];
        set({ savingText: next });
      };
      void job.then(release, release);
      return job;
    };

  let lastRewrite: Promise<unknown> | undefined;
  async function rewrite<T>(scope: number | 'all', run: () => Promise<T>) {
    const { projectGen: gen, textRewrite } = get();
    // Include already submitted asset edits in the history order, never later edits waiting on us.
    const earlier = [...rt.editorWrites];
    set({ textRewrite: textRewrite === null || textRewrite === scope ? scope : 'all' });
    const job = enqueue(gen, async () => {
      if (earlier.length) await Promise.allSettled(earlier);
      return current(gen) ? run() : null;
    });
    lastRewrite = job;
    try {
      return await job;
    } finally {
      if (lastRewrite === job && current(gen)) set({ textRewrite: null });
    }
  }

  return { blocked, order, rewrite };
}
