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
  SampleWindow,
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
      /** Applied alone, this change leaves the title of its chapter blank. */
      blanksTitle: boolean;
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

export function keyOf(occ: ChangeOccurrence): string {
  return occurrenceKey(occ.node_id, occ.block_index, occ.ordinal);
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

/** The occurrences `keys` name, by the node they are in. */
export function occurrencesByNode(keys: readonly string[]): Map<number, ChangeOccurrence[]> {
  const out = new Map<number, ChangeOccurrence[]>();
  for (const occ of buildOccurrenceList(keys)) {
    const list = out.get(occ.node_id);
    if (list) list.push(occ);
    else out.set(occ.node_id, [occ]);
  }
  return out;
}

/** Names the title or block that an occurrence or a sample is in. */
export function blockKeyOf({ node_id, block_index }: Pick<ChangeOccurrence, 'node_id' | 'block_index'>): string {
  return `${node_id}:${block_index ?? 'title'}`;
}

/**
 * The chapters whose title the engine would refuse to leave blank. One unticked change is enough to
 * keep a title, because its text stays.
 */
export function titlesLeftBlank(
  emptied: readonly number[] | undefined,
  skippedKeys: readonly string[],
): number[] {
  if (!emptied?.length) return [];
  const kept = new Set(buildOccurrenceList(skippedKeys).map(blockKeyOf));
  return emptied.filter((node_id) => !kept.has(blockKeyOf({ node_id, block_index: null })));
}

/** `occurrences` by the title or block they are in, each list in reading order. */
export function occurrencesByBlock(
  occurrences: readonly ChangeOccurrence[],
): Map<string, ChangeOccurrence[]> {
  const out = new Map<string, ChangeOccurrence[]>();
  for (const occ of [...occurrences].sort((a, b) => a.ordinal - b.ordinal)) {
    const key = blockKeyOf(occ);
    const list = out.get(key);
    if (list) list.push(occ);
    else out.set(key, [occ]);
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

/** Quotes and ellipses can be separate changes with no unchanged text between them. */
function sampleContext(segments: readonly DiffSegment[], index: number, direction: -1 | 1): string {
  const maxChars = 28;
  const left = direction === -1;
  let text = '';
  for (let i = index + direction; segments[i] && text.length <= maxChars; i += direction) {
    const segment = segments[i];
    if (segment.clipped || !segment.text) break;
    text = left ? segment.text + text : text + segment.text;
    if (isContext(segment) && /[\p{L}\p{N}]/u.test(segment.text)) break;
  }
  const clean = text.replace(/\s+/g, ' ');
  if (clean.length <= maxChars) return clean;
  if (left) {
    const slice = clean.slice(-maxChars).replace(/^[\uDC00-\uDFFF]/, '');
    const spaceIdx = slice.indexOf(' ');
    return spaceIdx > 2 && spaceIdx < 12 ? `…${slice.slice(spaceIdx + 1)}` : `…${slice}`;
  }
  const slice = clean.slice(0, maxChars).replace(/[\uD800-\uDBFF]$/, '');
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

  for (let i = 0; i < segments.length; i++) {
    const seg = segments[i];
    if (isContext(seg)) continue;
    const ordinal = seg.ordinal ?? fallbackOrdinal;
    fallbackOrdinal += 1;

    const key = occurrenceKey(sample.node_id, blockIndex, ordinal);
    // Only the start of a clipped change is here. Its marks stay on that text and draw no result,
    // because the start of one would read as all of it.
    const { clipped } = seg;
    const plainStart = seg.plain_start;
    const plainEnd = clipped && plainStart != null ? plainStart + seg.text.length : seg.plain_end;
    const change = {
      key,
      nodeId: sample.node_id,
      blockIndex,
      ordinal,
      plainStart,
      plainEnd,
      expect: seg.text,
      after: clipped ? undefined : seg.after,
      skipped: false,
      current: false,
    };
    const marks: EditTextMark[] = (seg.marks ?? []).map((m, leaf) => ({
      ...change,
      leaf: m.leaf,
      start: m.start,
      end: m.end,
      runs: leaf === 0 && !clipped ? seg.runs : undefined,
      continuation: leaf > 0,
    }));
    if (!marks.length && plainStart != null && plainEnd != null) {
      marks.push({ ...change, start: plainStart, end: plainEnd });
    }
    const rest = clipped ? '…' : '';

    items.push({
      key,
      nodeId: sample.node_id,
      blockIndex,
      ordinal,
      locationKind: sample.location_kind,
      leftContext: sampleContext(segments, i, -1),
      before: seg.text + rest,
      after: (seg.after ?? seg.text) + rest,
      rightContext: clipped ? '' : sampleContext(segments, i, 1),
      isFirstInSample: items.length === 0,
      marks,
    });
  }
  return items;
}

/** How many changes of a block its sample leaves out. */
export function unlistedChanges(sample: TypographyDiffSample): number {
  return sample.count - (sample.segments ?? []).filter((seg) => !isContext(seg)).length;
}

/** How many changes of a block have no result to draw: those left out, and one that is clipped. */
export function undrawnChanges(sample: TypographyDiffSample): number {
  return unlistedChanges(sample) + (sample.segments ?? []).filter((seg) => seg.clipped).length;
}

/** All changes of the blocks in `samples`, listed or not. */
export function countChanges(samples: readonly TypographyDiffSample[]): number {
  return samples.reduce((sum, sample) => sum + sample.count, 0);
}

/**
 * Every listed occurrence of one chapter, from all its samples. The positions also count the
 * changes a block has before and after the ones its sample lists.
 */
export function chapterOccurrences(samples: readonly TypographyDiffSample[]): ChapterOccurrence[] {
  const out: ChapterOccurrence[] = [];
  let before = 0;
  for (const sample of samples) {
    let position = before + (sample.occurrence_offset ?? 0);
    for (const item of extractSampleOccurrences(sample)) out.push({ ...item, position: position += 1 });
    before += sample.count;
  }
  return out;
}

/** The position of the match `key` in its chapter, listed or not. A search numbers every match. */
export function matchPosition(
  samples: readonly TypographyDiffSample[],
  key: string | null,
): number | undefined {
  const occ = key === null ? null : parseOccurrenceKey(key);
  const index = samples.findIndex((sample) =>
    sample.node_id === occ?.node_id && (sample.block_index ?? null) === occ.block_index);
  return occ && index >= 0 && occ.ordinal < samples[index]!.count
    ? countChanges(samples.slice(0, index)) + occ.ordinal + 1
    : undefined;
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

/** Whether `sample` leaves out changes of its block up to the one numbered `ordinal`. */
function endsBefore(sample: TypographyDiffSample, ordinal: number): boolean {
  const listed = (sample.segments ?? []).filter((seg) => !isContext(seg));
  return listed.length < sample.count && (listed.at(-1)?.ordinal ?? -1) < ordinal;
}

/** Each change `sample` lists, between the text on both sides of it. */
function changesInContext(sample: TypographyDiffSample): [DiffSegment, DiffSegment, DiffSegment][] {
  const segments = sample.segments ?? [];
  const context = (seg: DiffSegment | undefined) => seg && isContext(seg) ? seg : { text: '' };
  return segments.flatMap((seg, i) =>
    isContext(seg) ? [] : [[context(segments[i - 1]), seg, context(segments[i + 1])]]);
}

/** Reads the title and blocks of a chapter in `window` as they are without the changes in `skip`. */
type ReadBlocks = (
  window: SampleWindow,
  skip?: ChangeOccurrence[],
) => Promise<readonly TypographyDiffSample[] | null>;

/** The window of `blocks`. One that names blocks takes in no title, so with a title it is the chapter. */
function windowOf(blocks: readonly TypographyDiffSample[]): SampleWindow {
  const first = blocks[0]!.block_index;
  return first == null ? {} : { block_start: first, block_end: blocks.at(-1)!.block_index! + 1 };
}

/** `samples` with every change up to the `last` one of each block, however many reports list them. */
async function readOn(
  samples: readonly TypographyDiffSample[],
  last: ReadonlyMap<string, number>,
  read: ReadBlocks,
  skip?: ChangeOccurrence[],
): Promise<TypographyDiffSample[] | null> {
  const out: TypographyDiffSample[] = [];
  for (let sample of samples) {
    const end = last.get(blockKeyOf(sample));
    while (end !== undefined && endsBefore(sample, end)) {
      const occurrence_offset = sample.count - unlistedChanges(sample);
      const part = await read({ ...windowOf([sample]), occurrence_offset }, skip);
      const next = part?.[0] && changesInContext(part[0]);
      if (!next?.length) return null;
      const wanted = next.filter(([, seg]) => seg.ordinal! <= end);
      sample = { ...sample, segments: [...sample.segments!, ...wanted.flat()] };
      if (wanted.length < next.length) break;
    }
    out.push(sample);
  }
  return out;
}

/** `blocks` with the changes of `reread`, a dry run without the `unticked` ones, which stay listed. */
function mergeReread(
  blocks: readonly TypographyDiffSample[],
  reread: readonly TypographyDiffSample[],
  unticked: readonly ChangeOccurrence[],
): TypographyDiffSample[] {
  const now = new Map(reread.map((sample) => [blockKeyOf(sample), sample]));
  const left = new Set(unticked.map(keyOf));
  const changed = new Set(unticked.map(blockKeyOf));
  return blocks.map((block) => {
    if (!changed.has(blockKeyOf(block))) return block;
    const ticked = now.get(blockKeyOf(block));
    const kept = changesInContext(block)
      .filter(([, seg]) => left.has(occurrenceKey(block.node_id, block.block_index, seg.ordinal!)));
    const segments = [...ticked ? changesInContext(ticked) : [], ...kept]
      .sort(([, a], [, b]) => a.ordinal! - b.ordinal!)
      .flat();
    return { ...block, count: (ticked?.count ?? 0) + kept.length, segments };
  });
}

/**
 * `blocks` as the edit leaves them without the `unticked` changes, which stay listed. Only the core
 * can say what the others do then, in plain text as in code: those of a pattern can undo each other,
 * a tab in code fills to another stop, and a report has room for more of a long block. Leaving out
 * some can turn another one from a match that does nothing into a change, so it goes on until none
 * is left to find. `null` when a read fails.
 */
export async function settleBlocks(
  blocks: readonly TypographyDiffSample[],
  unticked: readonly ChangeOccurrence[],
  read: ReadBlocks,
): Promise<readonly TypographyDiffSample[] | null> {
  const last = new Map(Array.from(occurrencesByBlock(unticked), ([key, occs]) => [key, occs.at(-1)!.ordinal]));
  let settled = await readOn(blocks, last, read);
  let skip: ChangeOccurrence[] = [];
  while (settled) {
    const listed = collectOccurrenceKeys(settled);
    const found = unticked.filter((occ) => listed.has(keyOf(occ)));
    if (found.length === skip.length) return settled;
    skip = found;
    const first = await read(windowOf(blocks), skip);
    const reread = first && await readOn(first, last, read, skip);
    settled = reread && mergeReread(settled, reread, skip);
  }
  return null;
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

/** The title of each node in the tree and the containers it is in (e.g. `Part I › Book 1`), if any. */
export function buildNodeLabels(
  tree: readonly NodeSummary[],
): Map<number, { title: string; path: string | null }> {
  const out = new Map<number, { title: string; path: string | null }>();
  const walk = (nodes: readonly NodeSummary[], trail: string[]) => {
    for (const node of nodes) {
      const title = nodeDisplayTitle(node);
      out.set(node.id, { title, path: trail.join(' › ') || null });
      if (node.children.length > 0) walk(node.children, [...trail, title]);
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
  const selected = only && new Set(only.map(blockKeyOf));
  return (key: string): number | null => {
    const occ = parseOccurrenceKey(key);
    if (!occ || (nodes && !nodes.has(occ.node_id))) return null;
    if (blocks && (occ.block_index == null || !blocks.has(occ.block_index))) return null;
    if (selected && !selected.has(blockKeyOf(occ))) return null;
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

/** The title and text of one node. A part does not stand for the chapters below it here. */
export function ownScope(nodeId: number): Pick<ReplaceTextOptions, 'scopeNodeIds' | 'ownOnly'> {
  return { scopeNodeIds: [nodeId], ownOnly: true };
}

type Search = (opts: ReplaceTextOptions) => Promise<ReplaceReport | null>;
type SearchQuery = Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;

/**
 * More of the chapter whose matches `first` begins to list, or `null` when the book has changed
 * since. Shared captions keep the scope of the query.
 */
async function readMoreMatches(
  replaceText: Search,
  query: SearchQuery,
  chapterId: number,
  keepScope: boolean,
  first: ReplaceReport,
  window: SampleWindow,
): Promise<TypographyDiffSample[] | null> {
  const page = await replaceText({
    ...query,
    ...(!keepScope && ownScope(chapterId)),
    dryRun: true,
    samples: { ...window, node_id: chapterId },
  });
  return page && page.state_version === first.state_version && page.samples_total === first.samples_total
    ? page.samples
    : null;
}

/**
 * The ribbon search report with the matches of every block in the open chapter. The first read keeps
 * the query's scope for counts. Stepping back into a chapter needs its last block, so a failed page
 * cannot turn the first page into the whole chapter.
 */
export async function readChapterMatches(
  replaceText: Search,
  query: SearchQuery,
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
    const window = { offset: first.samples.length + offset, limit: pageSize };
    const samples = await readMoreMatches(replaceText, query, chapterId, keepScope, first, window);
    return samples && { samples, total: total - first.samples.length };
  }, isCancelled);
  if (!rest) return isCancelled() ? first : null;
  return { ...first, samples: [...first.samples, ...rest] };
}

/**
 * The match at `position` of the open chapter, and `report` with that match listed. A report lists
 * only a part of a block with very many matches, or with very long ones. When the match is in
 * another part, that one takes the place of the part listed now. `null` when a read fails.
 */
export async function listMatchAt(
  replaceText: Search,
  query: SearchQuery,
  chapterId: number,
  report: ReplaceReport,
  position: number,
  keepScope = false,
): Promise<{ report: ReplaceReport; match: ChapterOccurrence } | null> {
  const { samples } = report;
  const matchIn = (listed: readonly TypographyDiffSample[]) =>
    chapterOccurrences(listed).find((occ) => occ.position === position);
  const match = matchIn(samples);
  if (match) return { report, match };

  let at = position - 1;
  let offset = 0;
  while (offset < samples.length && at >= samples[offset]!.count) at -= samples[offset++]!.count;
  const block = samples[offset];
  if (!block) return null;
  // A part of the same length, so the next steps in the same direction find their matches in it.
  // Matches differ in size, so it can end too soon. One that starts with the match always lists it.
  const length = block.count - unlistedChanges(block);
  const start = at < (block.occurrence_offset ?? 0) ? at + 1 - length : Math.min(at, block.count - length);
  for (const occurrence_offset of [Math.max(0, start), at]) {
    const window = { offset, limit: 1, occurrence_offset };
    const part = await readMoreMatches(replaceText, query, chapterId, keepScope, report, window);
    if (part?.length !== 1) return null;
    const listed = samples.map((sample, i) => i === offset ? part[0]! : sample);
    const match = matchIn(listed);
    if (match) return { report: { ...report, samples: listed }, match };
  }
  return null;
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
