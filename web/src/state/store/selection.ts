import type {
  ChapterPreview,
  ChapterView,
  StructureReport,
  VolumeEstimate,
} from '@/client/types';
import { chapterLocation, findNodeSummary } from '@/state/structureTree';
import { containsBlock } from './chapterWindow';
import { findFirstLeafNodeId } from './helpers';
import type {
  SelectionKeys,
  SliceStatePatch,
  StoreGet,
  StoreSet,
  StudioState,
  StudioStore,
} from './types';

/** Default selection state for a newly created or cleared store. */
export const INITIAL_SELECTION: Pick<StudioState, SelectionKeys> = {
  activeVolumeId: 1,
  selectedNodeId: null,
  activeChapter: null,
  chapterPreview: null,
};

/**
 * Snapshot of a selection pick or preview request. Passed to `showForPick` so async replies land
 * only while the pick that requested them is still current.
 */
export interface SelectionPick {
  readonly gen: number;
  readonly volSeq: number;
  readonly nodeSeq: number;
  readonly userNodeSeq: number;
  readonly volumeId: number;
  readonly nodeId: number | null;
  readonly volumeToken: number | null;
  /** When set, `showForPick` also requires this volume sequence to match. */
  readonly checkVolSeq: boolean;
  /** When set, `showForPick` also requires `nodeSeq` to match. */
  readonly checkNodeSeq: boolean;
  /** When set, `showForPick` requires `activeVolumeId === volumeId`. */
  readonly checkVolumeId: boolean;
  /** When set, `showForPick` requires `previewReqSeq` to match. */
  readonly previewReqSeq?: number;
  /** True when `beginPreview` was called for an already-superseded pick. */
  readonly stale?: boolean;
}

/** Stable identity of a physical book captured before structural work that may renumber books. */
export interface BookRef {
  readonly volumeId: number;
  readonly token: number | null;
  readonly chapters: readonly number[];
}

export type ExtraPatch = SliceStatePatch | ((state: StudioStore) => SliceStatePatch);

export interface PickOptions {
  volumeId?: number;
  nodeId?: number | null;
  chapter?: ChapterView | null;
  preview?: ChapterPreview | null;
  /** Rebuild the stable book-identity map from this newly loaded or cleared structure. */
  report?: StructureReport | null;
  /** Advance the volume sequence (default: `volumeId !== undefined`). */
  bumpVolume?: boolean;
  /** Advance the node sequence (default: `nodeId !== undefined`). */
  bumpNode?: boolean;
  /**
   * Advance the user-pick sequence and clear any pending book switch (default: `bumpNode`).
   * Pass `false` for deferred view syncs that must invalidate older chapter reads without
   * cancelling a queued book switch.
   */
  bumpUserPick?: boolean;
  /** Co-committed non-selection fields applied in the same atomic Zustand update. */
  extra?: ExtraPatch;
}

export interface ShowForPickUpdate {
  chapter?:
    | ChapterView
    | null
    | ((current: ChapterView | null) => ChapterView | null | undefined);
  preview?: ChapterPreview | null;
  /**
   * Drop `chapterPreview` when it belongs to another chapter than the currently selected node
   * (used when a stale cached compile is evicted after a mid-switch chapter pick).
   */
  clearPreviewIfMismatch?: boolean;
  /** Optional guard requiring `state.selectedNodeId === expectedSelectedNodeId`. */
  expectedSelectedNodeId?: number | null;
  /** Co-committed non-selection fields applied in the same atomic Zustand update. */
  extra?: ExtraPatch;
}

export interface RefreshInPlaceOptions {
  /** Re-reconcile active volume and selected node against a freshly inspected structure report. */
  report?: StructureReport;
  /** Explicit target volume after a book-renumbering operation (e.g. physical split). */
  preferredVolumeId?: number;
  /** Replacement node when the currently selected node disappeared from `report`. */
  fallbackNodeId?: number | null;
  /** Node explicitly removed by the structural operation even if a fixture report still lists it. */
  removedNodeId?: number | null;
  /** Structural result to select in the new report unless the user has moved on. */
  selectResult?: { started: SelectionPick; nodeId: number };
  /** Invalidate reads of the previous source even if the new one reuses node IDs. */
  bumpNode?: boolean;
  /** Replace `activeChapter` in place. */
  chapter?: ChapterView | null;
  /** Only write `chapter` when `state.activeChapter?.node_id === onlyIfLoadedNode`. */
  onlyIfLoadedNode?: number;
  /** Skip the update if `state.projectGen !== expectedGen`. */
  expectedGen?: number;
  /** Co-committed non-selection fields applied in the same atomic Zustand update. */
  extra?: ExtraPatch;
}

export interface RefreshInPlaceResult {
  readonly pick: SelectionPick;
  /** The chapter to show for the selected row in the refreshed report. */
  readonly leafId?: number;
  readonly needsChapter?: boolean;
  /** True when structural reconciliation moved the selection to another node, leaf, or book. */
  readonly changed?: boolean;
}

/** A delayed navigation or paging response cannot roll back a committed edit. */
function olderChapter(next: ChapterView | null, current: ChapterView | null) {
  return next?.state_version !== undefined && current?.state_version !== undefined &&
    next.node_id === current.node_id && next.state_version < current.state_version;
}

export interface SelectionController {
  /** Record an explicit user/navigation pick or project load/reset. */
  pick: (opts: PickOptions) => SelectionPick;
  /** Apply fetched chapter or preview content only while `target` is still current. */
  showForPick: (target: SelectionPick, update: ShowForPickUpdate) => boolean;
  /** Update selection after a structural refresh or in-place chapter update without clobbering newer picks. */
  refreshInPlace: (opts: RefreshInPlaceOptions) => RefreshInPlaceResult;
  /** Capture the current selection sequences without mutating state. */
  snapshot: () => SelectionPick;
  /** Derive a volume-scoped token from `pick` (matches same book even after a mid-switch chapter pick). */
  volumeScope: (pick: SelectionPick) => SelectionPick;
  /** Allocate a preview request sequence bound to an optional pick or volume. */
  beginPreview: (opts?: {
    pick?: SelectionPick;
    volumeId?: number;
    checkNodeSeq?: boolean;
  }) => SelectionPick;
  /** True while `pick` has not been superseded by a project change, volume switch, chapter pick, or newer preview. */
  isPickCurrent: (pick: SelectionPick) => boolean;
  /** True while `pick`'s book switch is still the active book in the same project generation. */
  isVolumePickCurrent: (pick: SelectionPick) => boolean;
  /** True while no explicit chapter or book pick has been requested since `pick` was captured. */
  isUserPickCurrent: (pick: SelectionPick) => boolean;
  /** Capture a physical book's stable identity and chapter membership before structural work. */
  captureBookRef: (volumeId: number) => BookRef;
  /** Resolve a captured `BookRef` to its current `volume_id`, or `null` when none of its chapters remain. */
  resolveBookRef: (ref: BookRef) => number | null;
  /** Claim the next selection while the current book is still being edited. */
  beginWaitingBookPick: () => SelectionPick;
  /** Advance all sequences and clear stable book identities on project transition. */
  resetSequences: () => void;
}

function resolveExtra(extra: ExtraPatch | undefined, state: StudioStore): SliceStatePatch {
  if (!extra) return {};
  return typeof extra === 'function' ? extra(state) : extra;
}

function overlapCount(a: readonly number[], bSet: ReadonlySet<number>): number {
  let count = 0;
  for (const id of a) {
    if (bSet.has(id)) count += 1;
  }
  return count;
}

/**
 * Single owner of the four selection fields (`selectedNodeId`, `activeChapter`, `chapterPreview`,
 * `activeVolumeId`), their monotonic sequence guards, and stable physical-book identity across
 * renumberings. Only this module holds raw `StoreSet`; all slices receive `SliceSet` which
 * excludes `SelectionKeys` at compile time.
 */
export function createSelectionController(
  set: StoreSet,
  get: StoreGet,
  onSelectionInvalidated?: () => void,
): SelectionController {
  let volSeq = 0;
  let nodeSeq = 0;
  let userNodeSeq = 0;
  let previewReqSeq = 0;

  let nextVolumeToken = 1;
  let tokenByVolId = new Map<number, number>();
  let chaptersByToken = new Map<number, readonly number[]>();
  let activeVolumeToken: number | null = null;

  const rebuildVolumeIdentities = (
    volumes: readonly VolumeEstimate[],
    reset: boolean,
  ): void => {
    const prevTokenByVolId = reset ? new Map<number, number>() : tokenByVolId;
    const prevChaptersByToken = reset ? new Map<number, readonly number[]>() : chaptersByToken;
    const nextTokenByVolId = new Map<number, number>();
    const nextChaptersByToken = new Map<number, readonly number[]>();
    const claimedTokens = new Set<number>();

    for (const v of volumes) {
      const ids = v.node_ids ?? [];
      let matchedToken: number | null = null;
      if (ids.length > 0) {
        const idSet = new Set(ids);
        // Prefer the previous book token whose chapters overlap most (tie-break by earlier first chapter).
        let bestOverlap = 0;
        let bestFirstPos = Number.POSITIVE_INFINITY;
        for (const [token, prevIds] of prevChaptersByToken) {
          if (claimedTokens.has(token) || prevIds.length === 0) continue;
          const overlap = overlapCount(prevIds, idSet);
          if (overlap === 0) continue;
          const firstPos = ids.indexOf(prevIds[0]!);
          const effectiveFirst = firstPos >= 0 ? firstPos : Number.POSITIVE_INFINITY;
          if (
            overlap > bestOverlap ||
            (overlap === bestOverlap && effectiveFirst < bestFirstPos)
          ) {
            bestOverlap = overlap;
            bestFirstPos = effectiveFirst;
            matchedToken = token;
          }
        }
      } else {
        const prevSame = prevTokenByVolId.get(v.volume_id);
        if (prevSame !== undefined && !claimedTokens.has(prevSame)) {
          matchedToken = prevSame;
        }
      }
      const token = matchedToken ?? nextVolumeToken++;
      claimedTokens.add(token);
      nextTokenByVolId.set(v.volume_id, token);
      nextChaptersByToken.set(token, ids);
    }

    tokenByVolId = nextTokenByVolId;
    chaptersByToken = nextChaptersByToken;
  };

  const resolveVolumeByChapters = (
    volumes: readonly VolumeEstimate[],
    chapters: readonly number[],
  ): number | null => {
    if (chapters.length === 0) return null;
    const holder = new Map<number, number>();
    for (const v of volumes) {
      for (const id of v.node_ids ?? []) holder.set(id, v.volume_id);
    }
    const kept = chapters.find((id) => holder.has(id));
    return kept !== undefined ? holder.get(kept)! : null;
  };

  const snapshot = (): SelectionPick => {
    const s = get();
    return {
      gen: s.projectGen,
      volSeq,
      nodeSeq,
      userNodeSeq,
      volumeId: s.activeVolumeId,
      nodeId: s.selectedNodeId,
      volumeToken: activeVolumeToken,
      checkVolSeq: true,
      checkNodeSeq: true,
      checkVolumeId: false,
    };
  };

  const isPickCurrent = (pick: SelectionPick): boolean => {
    if (pick.stale) return false;
    const s = get();
    if (s.projectGen !== pick.gen) return false;
    if (pick.checkVolSeq && volSeq !== pick.volSeq) return false;
    if (pick.checkNodeSeq && nodeSeq !== pick.nodeSeq) return false;
    if (pick.checkVolumeId && s.activeVolumeId !== pick.volumeId) return false;
    if (pick.previewReqSeq !== undefined && previewReqSeq !== pick.previewReqSeq) return false;
    return true;
  };

  const isVolumePickCurrent = (pick: SelectionPick): boolean => {
    if (pick.stale) return false;
    const s = get();
    return s.projectGen === pick.gen && volSeq === pick.volSeq && s.activeVolumeId === pick.volumeId;
  };

  const isUserPickCurrent = (pick: SelectionPick): boolean => {
    if (pick.stale) return false;
    return get().projectGen === pick.gen && userNodeSeq === pick.userNodeSeq;
  };

  const volumeScope = (pick: SelectionPick): SelectionPick => ({
    ...pick,
    checkVolSeq: true,
    checkNodeSeq: false,
    checkVolumeId: true,
    previewReqSeq: undefined,
  });

  const beginPreview = (opts?: {
    pick?: SelectionPick;
    volumeId?: number;
    checkNodeSeq?: boolean;
  }): SelectionPick => {
    if (opts?.pick && !isPickCurrent(opts.pick)) {
      return { ...opts.pick, stale: true };
    }
    const req = ++previewReqSeq;
    const base = opts?.pick ?? snapshot();
    const volumeId = opts?.volumeId ?? base.volumeId;
    return {
      ...base,
      volumeId,
      checkVolSeq: opts?.pick ? opts.pick.checkVolSeq : false,
      checkNodeSeq: opts?.checkNodeSeq ?? Boolean(opts?.pick?.checkNodeSeq),
      checkVolumeId: opts?.volumeId !== undefined || base.checkVolumeId,
      previewReqSeq: req,
      stale: false,
    };
  };

  const pick = (opts: PickOptions): SelectionPick => {
    const shouldBumpVol = opts.bumpVolume ?? opts.volumeId !== undefined;
    const shouldBumpNode = opts.bumpNode ?? opts.nodeId !== undefined;
    const shouldBumpUserPick = opts.bumpUserPick ?? shouldBumpNode;
    if (shouldBumpVol) volSeq += 1;
    if (shouldBumpNode) nodeSeq += 1;
    if (shouldBumpUserPick) userNodeSeq += 1;

    if (opts.report !== undefined) {
      if (opts.report === null) {
        tokenByVolId.clear();
        chaptersByToken.clear();
        activeVolumeToken = null;
      } else {
        rebuildVolumeIdentities(opts.report.volumes, true);
      }
    }

    set((s) => {
      const extraPatch = resolveExtra(opts.extra, s);
      const next: Partial<StudioStore> = {
        ...extraPatch,
        // Any explicit user pick supersedes a pending book switch immediately.
        ...((shouldBumpVol || shouldBumpUserPick) &&
        s.pendingVolumeId !== null &&
        extraPatch.pendingVolumeId === undefined
          ? { pendingVolumeId: null }
          : {}),
      };
      if (opts.volumeId !== undefined) next.activeVolumeId = opts.volumeId;
      if (opts.nodeId !== undefined) {
        next.selectedNodeId = opts.nodeId;
        if (opts.nodeId !== s.selectedNodeId) next.textSelection = null;
      }
      if (opts.chapter !== undefined) next.activeChapter = opts.chapter;
      if (opts.preview !== undefined) next.chapterPreview = opts.preview;
      return next;
    });

    const after = get();
    activeVolumeToken = tokenByVolId.get(after.activeVolumeId) ?? null;

    return {
      gen: after.projectGen,
      volSeq,
      nodeSeq,
      userNodeSeq,
      volumeId: after.activeVolumeId,
      nodeId: after.selectedNodeId,
      volumeToken: activeVolumeToken,
      checkVolSeq: true,
      checkNodeSeq: true,
      checkVolumeId: opts.volumeId !== undefined,
    };
  };

  const showForPick = (target: SelectionPick, update: ShowForPickUpdate): boolean => {
    if (!isPickCurrent(target)) return false;
    if (
      update.expectedSelectedNodeId !== undefined &&
      get().selectedNodeId !== update.expectedSelectedNodeId
    ) {
      return false;
    }
    let applied = false;
    set((s) => {
      const next: Partial<StudioStore> = {};
      if (update.chapter !== undefined) {
        const nextChapter =
          typeof update.chapter === 'function' ? update.chapter(s.activeChapter) : update.chapter;
        if (nextChapter === undefined || olderChapter(nextChapter, s.activeChapter)) {
          return s;
        }
        next.activeChapter = nextChapter;
        // A jump can replace the visible blocks within one chapter. Hidden selections
        // must never be acted on by Delete or a formatting command.
        if (nextChapter && s.textSelection && (s.textSelection.nodeId !== nextChapter.node_id ||
            s.textSelection.indices.some((index) => !containsBlock(nextChapter, index)))) {
          next.textSelection = null;
        }
      }
      if (update.preview !== undefined) {
        next.chapterPreview = update.preview;
      } else if (
        update.clearPreviewIfMismatch &&
        s.chapterPreview !== null &&
        s.chapterPreview.node_id !== s.selectedNodeId
      ) {
        next.chapterPreview = null;
      }
      const extraPatch = resolveExtra(update.extra, s);
      Object.assign(next, extraPatch);
      applied = true;
      return next;
    });
    return applied;
  };

  const refreshInPlace = (opts: RefreshInPlaceOptions): RefreshInPlaceResult => {
    const cur = get();
    if (opts.expectedGen !== undefined && cur.projectGen !== opts.expectedGen) {
      return { pick: snapshot() };
    }

    if (opts.report) {
      const report = opts.report;
      const prevActiveChapters =
        (activeVolumeToken !== null ? chaptersByToken.get(activeVolumeToken) : undefined) ??
        cur.structure?.volumes.find((v) => v.volume_id === cur.activeVolumeId)?.node_ids ??
        [];
      rebuildVolumeIdentities(report.volumes, false);

      let nextVolId: number;
      if (opts.preferredVolumeId !== undefined) {
        nextVolId =
          report.volumes.find((v) => v.volume_id === opts.preferredVolumeId)?.volume_id ??
          report.volumes[0]?.volume_id ??
          1;
      } else {
        // Follow the currently open book across renumberings by its chapter membership.
        const followedVolId = resolveVolumeByChapters(report.volumes, prevActiveChapters);
        nextVolId =
          followedVolId ??
          report.volumes.find((v) => v.volume_id === cur.activeVolumeId)?.volume_id ??
          report.volumes[0]?.volume_id ??
          1;
      }

      let nextNodeId = cur.selectedNodeId;
      if (report.source_kind === 'pdf') {
        nextNodeId = null;
      } else if (opts.selectResult && isUserPickCurrent(opts.selectResult.started)) {
        nextNodeId = opts.selectResult.nodeId;
      } else {
        const assignedAll = new Set<number>();
        for (const v of report.volumes) {
          for (const nid of v.node_ids ?? []) assignedAll.add(nid);
        }
        const removedExplicitly =
          opts.removedNodeId !== undefined &&
          opts.removedNodeId !== null &&
          nextNodeId === opts.removedNodeId;
        const existsInTree =
          nextNodeId !== null && findNodeSummary(report.tree, nextNodeId) !== null;
        const existsInVolumes = nextNodeId !== null && assignedAll.has(nextNodeId);
        if (nextNodeId === null || removedExplicitly || (!existsInTree && !existsInVolumes)) {
          const activeVol = report.volumes.find((v) => v.volume_id === nextVolId);
          nextNodeId = opts.fallbackNodeId ?? activeVol?.first_node ?? findFirstLeafNodeId(report.tree);
        }
      }

      // Excluding a divider's first chapter can move both Text and print to
      // another book even though the selected row itself has not changed.
      const location = nextNodeId === null ? null : chapterLocation(report, nextNodeId);
      nextVolId = location?.volumeId ?? nextVolId;
      const leafId = location?.leafId;
      const changed = nextNodeId !== cur.selectedNodeId ||
        (nextNodeId !== null && location?.container && chapterLocation(cur.structure, nextNodeId).leafId !== leafId);
      const needsChapter = changed && cur.activeChapter?.node_id !== leafId;
      // Invalidate earlier reads without cancelling a user pick waiting on booksSettled().
      if (changed) nodeSeq += 1;
      const replacePreview = changed || nextVolId !== cur.activeVolumeId;
      if (replacePreview) {
        previewReqSeq += 1;
        onSelectionInvalidated?.();
      }
      activeVolumeToken = tokenByVolId.get(nextVolId) ?? null;

      set((s) => ({
        ...resolveExtra(opts.extra, s),
        ...(needsChapter && { activeChapter: null, pendingTextScrollBlock: null, textSelection: null }),
        ...(replacePreview && { chapterPreview: null, previewSpreadPage: 1 }),
        ...(nextVolId !== s.activeVolumeId && {
          volumeSettings: null,
          images: [],
          inspectorPeek: null,
          inspectorOverrideDrafts: {},
          inspectorScrollTop: 0,
        }),
        activeVolumeId: nextVolId,
        selectedNodeId: nextNodeId,
      }));

      return { pick: snapshot(), leafId, needsChapter, changed: replacePreview };
    }

    if (opts.bumpNode) nodeSeq += 1;

    set((s) => {
      const next: Partial<StudioStore> = { ...resolveExtra(opts.extra, s) };
      if (opts.chapter !== undefined) {
        if ((opts.onlyIfLoadedNode === undefined || s.activeChapter?.node_id === opts.onlyIfLoadedNode)
          && !olderChapter(opts.chapter, s.activeChapter)) {
          next.activeChapter = opts.chapter;
        } else if (Object.keys(next).length === 0) {
          return s;
        }
      }
      return next;
    });

    return { pick: snapshot() };
  };

  const captureBookRef = (volumeId: number): BookRef => {
    const s = get();
    const token = tokenByVolId.get(volumeId) ?? null;
    const chapters =
      s.structure?.volumes.find((v) => v.volume_id === volumeId)?.node_ids ??
      (token !== null ? (chaptersByToken.get(token) ?? []) : []);
    return { volumeId, token, chapters: [...chapters] };
  };

  const resolveBookRef = (ref: BookRef): number | null => {
    const volumes = get().structure?.volumes ?? [];
    if (ref.chapters.length > 0) {
      return resolveVolumeByChapters(volumes, ref.chapters);
    }
    if (ref.token !== null) {
      for (const [vid, tok] of tokenByVolId) {
        if (tok === ref.token && volumes.some((v) => v.volume_id === vid)) return vid;
      }
    }
    return volumes.some((v) => v.volume_id === ref.volumeId) ? ref.volumeId : null;
  };

  const beginWaitingBookPick = (): SelectionPick => {
    // A queued click supersedes a structural result before it can open the new book.
    userNodeSeq += 1;
    return snapshot();
  };

  const resetSequences = () => {
    previewReqSeq += 1;
    volSeq += 1;
    nodeSeq += 1;
    userNodeSeq += 1;
    tokenByVolId.clear();
    chaptersByToken.clear();
    activeVolumeToken = null;
  };

  return {
    pick,
    showForPick,
    refreshInPlace,
    snapshot,
    volumeScope,
    beginPreview,
    isPickCurrent,
    isVolumePickCurrent,
    isUserPickCurrent,
    captureBookRef,
    resolveBookRef,
    beginWaitingBookPick,
    resetSequences,
  };
}
