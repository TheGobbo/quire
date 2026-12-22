import type {
  ChangeOccurrence,
  DiffSegment,
  HistoryScope,
  ImageDiagnostic,
  NodeMatchCount,
  NodeSummary,
  NodeTypographyCount,
  ReplaceReport,
  ReplaceTextOptions,
  RuleSamplePair,
  SampleLocationKind,
  SmartRule,
  TypographyDiffSample,
  StructureReport,
} from '@/client/types';
import type { EditTextMark, EditToolState, StudioState } from '@/state/store/types';
import { collectLeafIds, findNodeSummary, nodeDisplayTitle, printedNodeIds } from '@/state/structureTree';

type FindOptions = Pick<ReplaceTextOptions, 'caseSensitive' | 'wholeWord' | 'regex' | 'includeTitles'>;

export function sameFindOptions(a: FindOptions, b: FindOptions): boolean {
  return a.caseSensitive === b.caseSensitive && a.wholeWord === b.wholeWord && a.regex === b.regex &&
    a.includeTitles === b.includeTitles;
}

/** Occurrence keys, marks and chapter badges only describe the search that produced them. */
export function changedFind(
  patch: Partial<FindOptions & Pick<EditToolState, 'findQuery'>>,
): Partial<EditToolState> {
  return {
    ...patch,
    currentOccurrenceKey: null,
    skippedKeys: [],
    skipsResetChapter: null,
    activeChapterMarks: {},
    nodeMatchCounts: {},
  };
}

/** A part heading has no chapter of its own. Scoping to it would search its children. */
export function editChapterId({
  activeChapter,
  selectedNodeId,
  structure,
}: StudioState): number | null {
  const id = activeChapter?.node_id ?? selectedNodeId;
  if (id === null || activeChapter?.total_blocks) return id;
  const node = findNodeSummary(structure?.tree ?? [], id);
  return node && (node.block_count > 0 || !node.children.length) ? id : null;
}

/** Both clients treat an empty ID array as the whole manuscript. Never send an unavailable scope. */
export function editScopeIds(
  scope: EditToolState['scope'],
  book: number[] | undefined,
  chapter: number | null,
): number[] | null | undefined {
  if (scope === 'manuscript') return undefined;
  if (scope === 'book') return book?.length ? book : null;
  return chapter === null ? null : [chapter];
}

/** Pure divider titles have no assigned chapter ID, even when their chapters print. */
export function excludedReviewNodes(groups: ReviewGroupRow[], structure: StructureReport | null) {
  const excluded = new Set<number>();
  if (!structure || !groups.length) return excluded;
  const printed = printedNodeIds(structure.volumes);
  if (!printed.size) return excluded;
  const leaves = new Set(collectLeafIds(structure.tree));
  for (const { nodeId, isContainer } of groups) {
    if (!printed.has(nodeId) && (!isContainer || leaves.has(nodeId))) excluded.add(nodeId);
  }
  return excluded;
}

/** Every Smart Typography rule, in the order the engine reports them. */
export const SMART_RULES: readonly SmartRule[] = [
  'ellipsis',
  'dashes',
  'double_quotes',
  'single_quotes',
  'primes',
  'hebrew',
  'spaces',
];

/** Fallback example pairs before the first dry run or when a rule has 0 changes in scope. */
export const RULE_FALLBACK_EXAMPLES: Record<SmartRule, string> = {
  ellipsis: '... → …',
  dashes: '-- → —',
  double_quotes: '"a" → “a”',
  single_quotes: "'a' → ‘a’",
  primes: `5'11" → 5′11″`,
  hebrew: 'צה"ל → צה״ל',
  spaces: 'a␣␣b → a␣b',
};

export interface SampleOccurrenceItem {
  key: string;
  nodeId: number;
  blockIndex: number | null;
  ordinal: number;
  locationKind: SampleLocationKind;
  leftContext: string;
  before: string;
  after: string;
  rightContext: string;
  isFirstInSample: boolean;
  marks: EditTextMark[];
}

export interface ChapterOccurrence extends SampleOccurrenceItem {
  /** Its place among all occurrences of the chapter, from 1. */
  position: number;
}

export interface ReviewGroupRow {
  nodeId: number;
  isContainer: boolean;
  title: string;
  count: number;
}

export type ReviewTreeRow =
  | {
      kind: 'group';
      key: string;
      nodeId: number;
      title: string;
      count: number;
      skippedInGroup: number;
      open: boolean;
      containerPath: string | null;
    }
  | {
      kind: 'loading';
      key: string;
      nodeId: number;
    }
  | {
      kind: 'change';
      key: string;
      item: SampleOccurrenceItem;
      skipped: boolean;
    }
  | {
      /** The changes of a block that its sample leaves out. */
      kind: 'unlisted';
      key: string;
      count: number;
    }
  | {
      kind: 'more';
      key: string;
      nodeId: number;
      remaining: number;
    };

/** Stable occurrence key matching `ChangeOccurrence`. */
export function occurrenceKey(
  nodeId: number,
  blockIndex: number | null | undefined,
  ordinal: number,
): string {
  return `${nodeId}:${blockIndex ?? 'title'}:${ordinal}`;
}

export function parseOccurrenceKey(key: string): ChangeOccurrence | null {
  const parts = key.split(':');
  if (parts.length !== 3) return null;
  const nodeId = Number(parts[0]);
  const blockIndex = parts[1] === 'title' ? null : Number(parts[1]);
  const ordinal = Number(parts[2]);
  if (!Number.isInteger(nodeId) || !Number.isInteger(ordinal)) return null;
  if (blockIndex !== null && !Number.isInteger(blockIndex)) return null;
  return { node_id: nodeId, block_index: blockIndex, ordinal };
}

export function buildOccurrenceList(
  keys: readonly string[],
  filterNodeId?: number,
): ChangeOccurrence[] {
  const out: ChangeOccurrence[] = [];
  for (const key of keys) {
    const parsed = parseOccurrenceKey(key);
    if (!parsed) continue;
    if (filterNodeId !== undefined && parsed.node_id !== filterNodeId) continue;
    out.push(parsed);
  }
  return out;
}

/** Shows whitespace in change chips where a bare space or empty replacement would read as nothing. */
export function visibleWhitespace(text: string): string {
  if (text.length === 0) return '∅';
  if (/^[ \t\n\r]+$/.test(text)) {
    return text.replace(/ /g, '␣').replace(/\t/g, '⇥').replace(/\r?\n/g, '↵');
  }
  return text.replace(/\r?\n/g, '↵');
}

/** True when a before/after pair reads best as compact glyph boxes rather than word-level del/ins. */
export function isGlyphChange(before: string, after: string): boolean {
  const maxLen = Math.max(before.length, after.length);
  if (maxLen <= 3) return true;
  if (maxLen <= 6 && !/[\p{L}\p{N}]/u.test(before) && !/[\p{L}\p{N}]/u.test(after)) return true;
  return false;
}

/** Maps `by_node` entries (including container subtree sums) to a fast lookup table. */
export function buildNodeMatchCounts(
  entries: ReadonlyArray<NodeMatchCount | NodeTypographyCount>,
): Record<number, number> {
  const out: Record<number, number> = {};
  for (const entry of entries) {
    const count = 'substitutions' in entry ? entry.substitutions : entry.count;
    if (count > 0) out[entry.node_id] = count;
  }
  return out;
}

/** Review each edit once. The tree badges include descendants, the groups show direct edits. */
export function buildReviewGroups(
  entries: ReadonlyArray<NodeMatchCount | NodeTypographyCount>,
): ReviewGroupRow[] {
  const rows: ReviewGroupRow[] = [];
  for (const entry of entries) {
    const count = entry.is_container
      ? (entry.own_count ?? 0)
      : 'substitutions' in entry
        ? entry.substitutions
        : entry.count;
    if (count <= 0) continue;
    rows.push({
      nodeId: entry.node_id,
      isContainer: entry.is_container,
      title: entry.title,
      count,
    });
  }
  return rows;
}

/** Trims leading/trailing context around a change so one-line rows stay scannable. */
function trimContext(text: string, side: 'left' | 'right', maxChars = 28): string {
  const clean = text.replace(/\s+/g, ' ');
  if (clean.length <= maxChars) return clean;
  if (side === 'left') {
    const slice = clean.slice(clean.length - maxChars);
    const spaceIdx = slice.indexOf(' ');
    return spaceIdx > 2 && spaceIdx < 12 ? `…${slice.slice(spaceIdx + 1)}` : `…${slice}`;
  }
  const slice = clean.slice(0, maxChars);
  const spaceIdx = slice.lastIndexOf(' ');
  return spaceIdx > maxChars - 12 ? `${slice.slice(0, spaceIdx)}…` : `${slice}…`;
}

/** A match of a search has a number and no replacement. The text around matches has neither. */
function isContext(seg: DiffSegment): boolean {
  return seg.after === undefined && seg.ordinal == null;
}

/** Expands one `TypographyDiffSample` into individual clickable/skippable occurrence rows. */
export function extractSampleOccurrences(sample: TypographyDiffSample): SampleOccurrenceItem[] {
  const segments = sample.segments ?? [];
  const blockIndex = sample.block_index ?? null;
  const items: SampleOccurrenceItem[] = [];
  let fallbackOrdinal = 0;
  const contextAt = (index: number) => {
    const seg = segments[index];
    return seg && isContext(seg) ? seg.text : '';
  };

  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    if (isContext(seg)) continue;
    const ordinal = seg.ordinal ?? fallbackOrdinal;
    fallbackOrdinal += 1;

    const key = occurrenceKey(sample.node_id, blockIndex, ordinal);
    const change = {
      key,
      nodeId: sample.node_id,
      blockIndex,
      ordinal,
      plainStart: seg.plain_start,
      plainEnd: seg.plain_end,
      expect: seg.text,
      after: seg.after,
      skipped: false,
      current: false,
    };
    const marks: EditTextMark[] = (seg.marks ?? []).map((m, leaf) => ({
      ...change,
      leaf: m.leaf,
      start: m.start,
      end: m.end,
      runs: leaf === 0 ? seg.runs : undefined,
      continuation: leaf > 0,
    }));
    if (!marks.length && seg.plain_start != null && seg.plain_end != null) {
      marks.push({ ...change, start: seg.plain_start, end: seg.plain_end });
    }

    items.push({
      key,
      nodeId: sample.node_id,
      blockIndex,
      ordinal,
      locationKind: sample.location_kind,
      leftContext: trimContext(contextAt(i - 1), 'left'),
      before: seg.text,
      after: seg.after ?? seg.text,
      rightContext: trimContext(contextAt(i + 1), 'right'),
      isFirstInSample: items.length === 0,
      marks,
    });
  }
  return items;
}

/** How many changes of a block its sample leaves out. It always lists the first ones. */
export function unlistedChanges(sample: TypographyDiffSample): number {
  return sample.count - (sample.segments ?? []).filter((seg) => !isContext(seg)).length;
}

/**
 * Every listed occurrence of one chapter, from all its samples. The positions behind a block also
 * count the changes its sample leaves out.
 */
export function chapterOccurrences(samples: readonly TypographyDiffSample[]): ChapterOccurrence[] {
  const out: ChapterOccurrence[] = [];
  let before = 0;
  for (const sample of samples) {
    let position = before;
    for (const item of extractSampleOccurrences(sample)) out.push({ ...item, position: position += 1 });
    before += sample.count;
  }
  return out;
}

/** Builds the active chapter's title and block marks for Text view. */
export function buildChapterMarks(
  samples: readonly TypographyDiffSample[],
  activeNodeId: number | null,
  currentOccurrenceKey: string | null,
  skippedSet: ReadonlySet<string>,
): EditToolState['activeChapterMarks'] {
  if (activeNodeId === null || samples.length === 0) return {};
  const out: EditToolState['activeChapterMarks'] = {};
  for (const sample of samples) {
    if (sample.node_id !== activeNodeId) continue;
    const index = sample.block_index ?? 'title';
    const occs = extractSampleOccurrences(sample);
    for (const occ of occs) {
      if (occ.marks.length === 0) continue;
      const list = (out[index] ??= []);
      for (const m of occ.marks) {
        list.push({
          ...m,
          skipped: skippedSet.has(occ.key),
          current: occ.key === currentOccurrenceKey,
        });
      }
    }
  }
  return out;
}

/** Blocks that hold code, which the core lays out in lines: on its own or in a quote. */
const CODE_BLOCKS: ReadonlySet<SampleLocationKind> = new Set(['preformatted', 'blockquote']);

/**
 * The unticked changes in code blocks, in reading order. The others there look different without
 * them: a change moves the tab stops after it, and blank lines at an edge are not stored.
 */
export function untickedInCode(
  samples: readonly TypographyDiffSample[],
  skippedSet: ReadonlySet<string>,
): string[] {
  const code = samples.filter((sample) => CODE_BLOCKS.has(sample.location_kind));
  return [...collectOccurrenceKeys(code)].filter((key) => skippedSet.has(key));
}

/**
 * `samples` where the blocks of `unticked` have their other changes from `reread`, a dry run without
 * these. A change that does nothing without them is not in there and gets no mark.
 */
export function mergeReread(
  samples: readonly TypographyDiffSample[],
  reread: readonly TypographyDiffSample[],
  unticked: ReadonlySet<string>,
): TypographyDiffSample[] {
  const segments = new Map(reread.map((sample) => [sample.block_index, sample.segments ?? []]));
  return samples.map((sample) => {
    if (!CODE_BLOCKS.has(sample.location_kind)) return sample;
    const { node_id, block_index } = sample;
    const left = (sample.segments ?? []).filter((seg) =>
      seg.ordinal != null && unticked.has(occurrenceKey(node_id, block_index, seg.ordinal)));
    return left.length ? { ...sample, segments: [...segments.get(block_index) ?? [], ...left] } : sample;
  });
}

/** Formats a Smart Typography rule's real first sample or fallback example pair. */
export function formatRulePair(
  rule: SmartRule,
  firstSamples?: Partial<Record<SmartRule, RuleSamplePair>>,
): { before: string; after: string } {
  const real = firstSamples?.[rule];
  if (real) {
    return {
      before: visibleWhitespace(real.before),
      after: visibleWhitespace(real.after),
    };
  }
  const fallback = RULE_FALLBACK_EXAMPLES[rule];
  const parts = fallback.split(' → ');
  return {
    before: parts[0] ?? fallback,
    after: parts[1] ?? '',
  };
}

/** Maps each nested node to its parent container breadcrumb (e.g. `Part I › Book 1`). */
export function buildContainerPathMap(tree: readonly NodeSummary[]): Map<number, string> {
  const out = new Map<number, string>();
  const walk = (nodes: readonly NodeSummary[], trail: string[]) => {
    for (const node of nodes) {
      if (trail.length > 0) out.set(node.id, trail.join(' › '));
      if (node.children.length > 0) {
        walk(node.children, [...trail, nodeDisplayTitle(node)]);
      }
    }
  };
  walk(tree, []);
  return out;
}

/** Collects every valid occurrence key present in `samples`. */
export function collectOccurrenceKeys(samples: readonly TypographyDiffSample[]): Set<string> {
  const keys = new Set<string>();
  for (const sample of samples) {
    for (const occ of extractSampleOccurrences(sample)) {
      keys.add(occ.key);
    }
  }
  return keys;
}

/** A uniform update of a shared caption can fit even when a narrower edit
 * would need too many overrides. Read every page against the same budget. */
export function sharedCaptionNodes(
  images: readonly Pick<ImageDiagnostic, 'caption_override' | 'used_in_node_ids'>[],
): Set<number> {
  const ids = new Set<number>();
  for (const { caption_override, used_in_node_ids } of images) {
    if (caption_override && used_in_node_ids && used_in_node_ids.length > 1) {
      for (const id of used_in_node_ids) ids.add(id);
    }
  }
  return ids;
}

/** Only an edited block can shift ordinals within it, including nested captions. */
export function affectedReviewTargets(
  scope?: Pick<HistoryScope, 'node_ids' | 'blocks'>,
  only?: readonly ChangeOccurrence[],
) {
  const nodes = scope?.node_ids && new Set(scope.node_ids);
  const blocks = scope?.blocks && nodes?.size === 1 ? new Set(scope.blocks) : null;
  const selected = only && new Set(only.map((o) => `${o.node_id}:${o.block_index ?? 'title'}`));
  return (key: string): number | null => {
    const occ = parseOccurrenceKey(key);
    if (!occ || (nodes && !nodes.has(occ.node_id))) return null;
    if (blocks && (occ.block_index == null || !blocks.has(occ.block_index))) return null;
    if (selected && !selected.has(`${occ.node_id}:${occ.block_index ?? 'title'}`)) return null;
    return occ.node_id;
  };
}

/** One page of a node's dry-run samples, with the node's sample total. */
export interface SamplePage<T> {
  samples: T[];
  total: number;
}

/**
 * Reads every page of a sample window, so a caller that needs the whole node (Text view marks,
 * skip validation) never acts on the first page alone. `null` when any page fails.
 */
export async function fetchAllSamplePages<T>(
  fetchPage: (offset: number) => Promise<SamplePage<T> | null>,
  isCancelled: () => boolean = () => false,
): Promise<T[] | null> {
  const all: T[] = [];
  let total: number | undefined;
  while (true) {
    const page = await fetchPage(all.length);
    if (isCancelled() || !page) return null;
    total ??= page.total;
    if (page.total !== total || all.length + page.samples.length > total) return null;
    for (const sample of page.samples) all.push(sample);
    if (all.length === total) return all;
    if (!page.samples.length) return null;
  }
}

/**
 * The ribbon search report with every match of the open chapter. The first read keeps the query's
 * scope for counts. Keep the scope for shared captions on later pages too.
 * Stepping back into a chapter needs its last
 * match, so a failed page cannot turn the first page into the whole chapter.
 */
export async function readChapterMatches(
  replaceText: (opts: ReplaceTextOptions) => Promise<ReplaceReport | null>,
  query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>,
  chapterId: number,
  pageSize: number,
  isCancelled: () => boolean,
  keepScope = false,
): Promise<ReplaceReport | null> {
  const first = await replaceText({
    ...query,
    dryRun: true,
    samples: { node_id: chapterId, offset: 0, limit: pageSize },
  });
  if (!first) return null;
  const total = first.samples_total ?? first.samples.length;
  if (first.samples.length === total || isCancelled()) return first;
  if (!first.samples.length || first.samples.length > total) return null;
  const rest = await fetchAllSamplePages(async (offset) => {
    const page = await replaceText({
      ...query,
      scopeNodeIds: keepScope ? query.scopeNodeIds : [chapterId],
      dryRun: true,
      samples: { node_id: chapterId, offset: first.samples.length + offset, limit: pageSize },
    });
    return page && page.state_version === first.state_version && page.samples_total === total
      ? { samples: page.samples, total: total - first.samples.length }
      : null;
  }, isCancelled);
  if (!rest) return isCancelled() ? first : null;
  return { ...first, samples: [...first.samples, ...rest] };
}

// A completed manuscript Apply may dismiss only the review the reader submitted.
export function sameReviewSelection(before: StudioState, after: StudioState): boolean {
  const a = before.editTool;
  const b = after.editTool;
  return before.projectGen === after.projectGen && before.activeModal === after.activeModal &&
    before.selectedNodeId === after.selectedNodeId && before.activeVolumeId === after.activeVolumeId &&
    a.rescanToken === b.rescanToken && a.scope === b.scope && a.enabledRules === b.enabledRules &&
    a.findQuery === b.findQuery && a.replaceText === b.replaceText && sameFindOptions(a, b);
}

/** Returns the distinct node IDs referenced by `skippedKeys`. */
export function skippedNodeIds(skippedKeys: readonly string[]): number[] {
  const seen = new Set<number>();
  for (const key of skippedKeys) {
    const parsed = parseOccurrenceKey(key);
    if (parsed) seen.add(parsed.node_id);
  }
  return Array.from(seen);
}

/**
 * Drops skipped keys for `nodeId` that no longer exist after a targeted chapter rescan or apply,
 * preserving skips in every other chapter untouched.
 */
export function pruneSkippedKeysForNode(
  skippedKeys: readonly string[],
  nodeId: number,
  validKeysInNode: ReadonlySet<string> | null,
): { nextSkipped: string[]; prunedCount: number } {
  const prefix = `${nodeId}:`;
  const nextSkipped: string[] = [];
  let prunedCount = 0;
  for (const key of skippedKeys) {
    if (!key.startsWith(prefix)) {
      nextSkipped.push(key);
      continue;
    }
    if (validKeysInNode && validKeysInNode.has(key)) {
      nextSkipped.push(key);
    } else {
      prunedCount += 1;
    }
  }
  return { nextSkipped, prunedCount };
}

/**
 * Prunes skipped keys across one or more rescanned nodes using their freshly computed valid
 * occurrence key sets, preserving skips in every untouched chapter.
 */
export function pruneSkippedKeysForNodes(
  skippedKeys: readonly string[],
  validKeysByNode: ReadonlyMap<number, ReadonlySet<string> | null>,
): { nextSkipped: string[]; prunedCount: number; prunedNodeIds: number[] } {
  let running = [...skippedKeys];
  let totalPruned = 0;
  const prunedNodeIds: number[] = [];
  for (const [nodeId, validKeys] of validKeysByNode) {
    const res = pruneSkippedKeysForNode(running, nodeId, validKeys);
    running = res.nextSkipped;
    if (res.prunedCount > 0) {
      totalPruned += res.prunedCount;
      prunedNodeIds.push(nodeId);
    }
  }
  return { nextSkipped: running, prunedCount: totalPruned, prunedNodeIds };
}

/**
 * Drops skipped keys on a specific edited block (`nodeId`, `blockIndex`), where inline edits can
 * shift occurrence ordinals inside that block without touching sibling blocks.
 */
export function pruneSkippedKeysForBlock(
  skippedKeys: readonly string[],
  nodeId: number,
  blockIndex: number,
): { nextSkipped: string[]; prunedCount: number } {
  const prefix = `${nodeId}:${blockIndex}:`;
  const nextSkipped: string[] = [];
  let prunedCount = 0;
  for (const key of skippedKeys) {
    if (key.startsWith(prefix)) {
      prunedCount += 1;
    } else {
      nextSkipped.push(key);
    }
  }
  return { nextSkipped, prunedCount };
}

/**
 * Drops skipped keys at or after `minBlockIndex` inside `nodeId` after blocks are deleted and
 * later block indices shift downward, preserving earlier blocks and other chapters.
 */
export function pruneSkippedKeysFromBlockIndex(
  skippedKeys: readonly string[],
  nodeId: number,
  minBlockIndex: number,
): { nextSkipped: string[]; prunedCount: number } {
  const nextSkipped: string[] = [];
  let prunedCount = 0;
  for (const key of skippedKeys) {
    const parsed = parseOccurrenceKey(key);
    if (
      parsed &&
      parsed.node_id === nodeId &&
      parsed.block_index != null &&
      parsed.block_index >= minBlockIndex
    ) {
      prunedCount += 1;
    } else {
      nextSkipped.push(key);
    }
  }
  return { nextSkipped, prunedCount };
}
