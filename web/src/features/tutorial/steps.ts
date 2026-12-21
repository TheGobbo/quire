import { isCompileCurrent, isImposedViewCurrent, selectCurrentSheets } from '@/state/store/helpers';
import { encodeOutputSide, spreadStart } from '@/features/canvas/spreadMath';
import type { ChapterView, LineBounds, WidowOrphanIssue } from '@/client/types';
import type { MessageKey } from '@/i18n';
import type { RibbonTabId, StudioStore } from '@/state/studioStore';
import { draftLostTarget } from '@/state/store/textWrites';
import { PAGE_NUMBER_POSITIONS } from '@/features/bookOptions/bookOptions.options';
import { SEWING_MODES } from '@/features/imposeOptions/imposeOptions.options';
import { movedEndings } from './changeCues';
import { hasTypographicQuotes, quoteExample } from './editEvidence';
import { SAMPLE_MANIFEST, type SampleManifest } from './manifest';

/** Ideas the tutorial teaches, in order. The ledger proves no step names one before it is taught. */
export type ConceptKey =
  | 'spread'
  | 'text_view'
  | 'paragraph_edit'
  | 'ribbon_tab'
  | 'smart_typography'
  | 'book_options'
  | 'running_head'
  | 'compile'
  | 'craft_inspector'
  | 'short_trailing_page'
  | 'tighten_spacing'
  | 'widows_orphans'
  | 'signature'
  | 'sewing_marks'
  | 'imposition'
  | 'export_notes'
  | 'search';

export type StepId = 'spreads' | 'edit' | 'quotes' | 'typeset' | 'inspect' | 'endings' | 'impose' | 'export';

/** Store fields the row checks and ring chains read. */
export type TutorialSlice = Pick<
  StudioStore,
  | 'structure'
  | 'activeSpreadPage'
  | 'previewSpreadPage'
  | 'canvasView'
  | 'activeChapter'
  | 'textDrafts'
  | 'savingText'
  | 'smartTypographyCount'
  | 'ribbonTab'
  | 'ribbonSheetOpen'
  | 'activeModal'
  | 'volumeSettings'
  | 'printPreparations'
  | 'compileState'
  | 'diagnostics'
  | 'typographyPending'
  | 'inspectorOpen'
  | 'inspectorOpenSections'
  | 'inspectorNudgeState'
  | 'imposedOutput'
  | 'impositionPending'
  | 'reimposeOwed'
  | 'exportPreflight'
  | 'exportedImposedPdfCount'
>;

/** What a row check compares against besides the live store. */
export interface CheckContext {
  /** The store as it stood once the step's starter finished. */
  starter: TutorialSlice;
  manifest: SampleManifest;
}

/** The store fields a row reads, from the whole store. */
export function tutorialSlice(s: StudioStore): TutorialSlice {
  return {
    structure: s.structure,
    activeSpreadPage: s.activeSpreadPage,
    previewSpreadPage: s.previewSpreadPage,
    canvasView: s.canvasView,
    activeChapter: s.activeChapter,
    textDrafts: s.textDrafts,
    savingText: s.savingText,
    smartTypographyCount: s.smartTypographyCount,
    ribbonTab: s.ribbonTab,
    ribbonSheetOpen: s.ribbonSheetOpen,
    activeModal: s.activeModal,
    volumeSettings: s.volumeSettings,
    printPreparations: s.printPreparations,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    typographyPending: s.typographyPending,
    inspectorOpen: s.inspectorOpen,
    inspectorOpenSections: s.inspectorOpenSections,
    inspectorNudgeState: s.inspectorNudgeState,
    imposedOutput: s.imposedOutput,
    impositionPending: s.impositionPending,
    reimposeOwed: s.reimposeOwed,
    exportPreflight: s.exportPreflight,
    exportedImposedPdfCount: s.exportedImposedPdfCount,
  };
}

export interface RingEnv {
  /** Portrait phone: ribbon commands live in a tab sheet that opens from the ribbon tab. */
  phone: boolean;
  practice?: ParagraphPhase;
  /** Touch input: a key to press is named only where a keyboard can be assumed. */
  touch?: boolean;
  /** The sample's marked phrase is known, so the instructions may quote it. */
  marker?: boolean;
}

/** A sentence from the catalogs. */
export interface Say {
  key: MessageKey;
  /** Placeholders filled from studio keys, so a renamed control renames the sentence. */
  params?: Readonly<Record<string, MessageKey>>;
  /** What a screen reader hears instead, where `key` shows a symbol. */
  spoken?: MessageKey;
}

/**
 * One instruction and the one control it is about. The ring and the guide read the same cue, so
 * the sentence shown always names the control that is ringed.
 */
export interface Cue {
  /** The control, by `data-tutorial-target` or `data-testid`; null while there is nothing to touch. */
  target: string | null;
  say: Say;
  /** Said instead once the ring has found the control: `{command}` is its own label, which can carry a count. */
  named?: MessageKey;
  /** Controls that do exactly the same, ringed too while they show. */
  equals?: readonly string[];
}

/** What the ring found for the guide: a cue's control, or `RING_EXIT` for a dialog's exit. */
export interface RingFind {
  target: string;
  /** The control's own label, as the learner reads it. */
  label: string;
}

/** The control the ring found was no cue's: the exit of a dialog in front of them. */
export const RING_EXIT = 'exit';

/** The sentence the guide shows: `command`, when set, is the ringed control's own label. */
export interface Instruction {
  say: Say;
  command?: string;
}

const EXIT = press(RING_EXIT, 'common.close');

/** The instruction for the control the ring found, else for the first cue, which it looks for first. */
export function instructionFor(cues: readonly Cue[], found: RingFind | null): Instruction | null {
  const match = found && (found.target === RING_EXIT ? EXIT
    : cues.find((cue) => cue.target === found.target || cue.equals?.includes(found.target)));
  if (match && match.named && found.label) return { say: { ...match.say, key: match.named }, command: found.label };
  if (match) return { say: match.say };
  return cues[0] ? { say: cues[0].say } : null;
}

export interface TutorialRow {
  /** Stable id, `<step>.<row>`. */
  id: string;
  /** Reads store state only, never click counts. */
  done: (s: TutorialSlice, ctx: CheckContext) => boolean;
  /** Events stay earned. A required result must still pass while the lesson is open. */
  recheck?: true | ((
    s: TutorialSlice,
    previous: TutorialSlice,
    earned: (id: string) => boolean,
  ) => boolean);
  /**
   * Cues in order of preference: the ring takes the first control on screen, and the guide says
   * its instruction. Each later cue reveals an earlier one (its tab, its dialog, its section).
   * The ring waits when a visible control is busy. For a control behind an open modal it points
   * at the modal's exit, which the guide names by its own label.
   */
  cues: (s: TutorialSlice, env: RingEnv) => readonly Cue[];
  /** The last row may bypass actions made impossible by its result. */
  completesStep?: true;
}

/** Where a change shows: a box on a page of the spread, or a paragraph in Text view. */
export type ChangeAnchor =
  | { page: number; bounds?: LineBounds }
  | { nodeId: number; block: number };

/** What changed, as the guide names it. The wording belongs to the view. */
export type ChangeKind = 'quotes' | 'folio' | 'widow' | 'orphan' | 'short_page' | 'ending_moved';

/**
 * One spot the learner should look at after a change. `here`: the thing is now here. `gone`: the
 * thing was here and is not any more. The tutorial holds a cue until the learner leaves the step
 * or dismisses it by `key`.
 */
export interface ChangeCue {
  /** Unique among the cues one step returns, and stable while the change holds. */
  key: string;
  kind: ChangeKind;
  mode: 'here' | 'gone';
  anchor: ChangeAnchor;
  /** Numbers the note can quote: a line count, a page. */
  facts?: Readonly<Record<string, number>>;
  /** The title of the chapter the note names. */
  chapter?: string;
  /** The changed text as it read before, for the note's Before view. */
  before?: string;
}

export interface CueContext extends CheckContext {
  /** Rows of the step that passed, so a cue can follow the row that made the change. */
  latched: number;
  /** Every row passed. */
  done: boolean;
  /** Isolated lines the learner saw on this visit before turning the guard on. */
  seenBreaks: readonly WidowOrphanIssue[];
}

export interface TutorialStep {
  id: StepId;
  title: MessageKey;
  /** `{shortcut}` in it reads as the search shortcut for the learner's keyboard. */
  body: MessageKey;
  /** The body on a touch screen, when `body` names a key to press. */
  bodyTouch?: MessageKey;
  teaches: readonly ConceptKey[];
  requires: readonly ConceptKey[];
  rows: readonly TutorialRow[];
  /** The learner's task writes to the book, so a finished visit can be undone and done again. */
  changesBook?: true;
  /**
   * Puts the studio where the step begins. Runs on arrival (also when the learner jumps to the
   * step), before the `starter` snapshot is taken. Changes views, inspector sections and compiled
   * or imposed output only, never a book setting. An open dialog stays open; the ring then sits
   * on its exit. After each `await` it changes nothing more once `isCurrent()` is false: the
   * learner left the step or another book opened meanwhile.
   */
  starter: (get: () => StudioStore, m: SampleManifest, isCurrent: () => boolean) => Promise<void>;
  /**
   * The spots that show what the learner's change did, from the store alone. A step that
   * changes the book has one unless its result already sits where the learner looks.
   */
  changeCues?: (s: TutorialSlice, ctx: CueContext) => readonly ChangeCue[];
}

export function firstChapterId(s: Pick<StudioStore, 'structure'>): number | null {
  return s.structure?.volumes[0]?.first_node ?? s.structure?.tree[0]?.id ?? null;
}

/** The first chapter is open and its passage shows typographic quotes. */
export function curledPassage(s: Pick<StudioStore, 'structure' | 'activeChapter'>): boolean {
  return s.activeChapter?.node_id === firstChapterId(s) && hasTypographicQuotes(s.activeChapter);
}

const undoDepth = (s: Pick<StudioStore, 'structure'>) => s.structure?.undo_depth ?? 0;

/**
 * `chapter`: another chapter is loaded. `undo`: the marked paragraph is gone and history may hold
 * it. `lost`: nothing the lesson can offer would bring it back safely, so the learner skips.
 */
export type ParagraphPhase =
  | 'open' | 'chapter' | 'remove' | 'wrong' | 'save' | 'saving' | 'saved' | 'undo' | 'lost';

/** Deleting just the word leaves two spaces. Smart Typography can collapse them to one. */
function isCorrected(text: string, m: SampleManifest): boolean {
  return text === m.markerParagraph.replace(`${m.markerText} `, '') ||
    text === m.markerParagraph.replace(m.markerText, '');
}

/** A clause this long appears in no other paragraph of the chapter (`steps.test.ts`). */
const CLAUSE_CHARS = 30;

/** The text still carries a clause of the marked paragraph, however badly the rest was edited. */
function fromMarked(text: string, m: SampleManifest): boolean {
  return m.markerParagraph.split(/[,.] /u).some((clause) => clause.length >= CLAUSE_CHARS && text.includes(clause));
}

function markedBlock(chapter: ChapterView, m: SampleManifest) {
  return chapter.blocks.find((b) => b.index === m.targets.markerBlock);
}

/** Discarding a draft is enough to restore the paragraph while its saved text is sound. */
export function savedParagraphSound(chapter: ChapterView, m: SampleManifest): boolean {
  const block = markedBlock(chapter, m);
  return block?.kind === 'paragraph' && (block.text === m.markerParagraph || isCorrected(block.text, m));
}

/**
 * The saved block is the marked paragraph, intact or damaged. Its position or the chapter's length
 * cannot tell: after a deletion or a split, another paragraph can hold that slot. A paragraph whose
 * other half sits in another block is not ours to restore either, since that would repeat the half.
 */
function holdsMarked(chapter: ChapterView, m: SampleManifest): boolean {
  const block = markedBlock(chapter, m);
  return savedParagraphSound(chapter, m) ||
    (block?.kind === 'paragraph' && fromMarked(block.text, m) &&
      !chapter.blocks.some((b) => b !== block && fromMarked(b.text, m)));
}

/** The guide, editor and ring agree on the current draft and the last confirmed paragraph. */
export function paragraphPhase(s: TutorialSlice, m: SampleManifest): ParagraphPhase {
  const first = firstChapterId(s);
  const chapter = s.activeChapter;
  if (first === null) return 'open';
  if (chapter?.node_id !== first) return 'chapter';
  const key = `${first}:${m.targets.markerBlock}`;
  if (s.savingText[key]) return 'saving';
  if (chapter.state_version !== undefined && chapter.state_version < (s.structure?.review_version ?? 0)) {
    return 'open';
  }
  if (!holdsMarked(chapter, m)) {
    // A history entry for settings, another passage or a book-wide rewrite is not
    // a safe way to recover one paragraph. Only offer a local undo for this target.
    const scope = s.structure?.undo_scope;
    const local = scope?.affects_text && scope.node_ids?.length === 1 && scope.node_ids[0] === first &&
      (!scope.blocks || scope.blocks.includes(m.targets.markerBlock));
    return s.structure?.undo_depth && local ? 'undo' : 'lost';
  }
  const draft = s.textDrafts[key];
  if (draft && draftLostTarget(draft, chapter, m.targets.markerBlock)) {
    // The chapter changed size around the draft. Drop it only if it is the learner's attempt here.
    return fromMarked(draft.value, m) ? 'wrong' : 'lost';
  }
  const text = draft?.value ?? markedBlock(chapter, m)?.text ?? '';
  if (text === m.markerParagraph) return 'remove';
  if (isCorrected(text, m)) return draft ? 'save' : 'saved';
  return 'wrong';
}

export function markerRemoved(s: TutorialSlice, m: SampleManifest): boolean {
  return paragraphPhase(s, m) === 'saved';
}

function cue(target: string | null, key: MessageKey, params?: Say['params']): Cue {
  return { target, say: { key, params } };
}

/** A button, named by its own label once the ring finds it. */
export function press(target: string, command: MessageKey, equals?: readonly string[]): Cue {
  return { target, say: { key: 'tutorial.row.press', params: { command } }, named: 'tutorial.row.press', equals };
}

function open(target: string, name: MessageKey): Cue {
  return cue(target, 'tutorial.row.open', { name });
}

function tabCue(tab: RibbonTabId): Cue {
  return cue(`ribbon-tab-${tab}`, 'tutorial.row.openTab', { name: `ribbon.tab.${tab}` });
}

/** A ribbon command, or its tab until the tab (on a phone, the tab's sheet) shows it. */
function ribbonCommand(s: TutorialSlice, env: RingEnv, tab: RibbonTabId, command: Cue): readonly Cue[] {
  const shown = s.ribbonTab === tab && (!env.phone || s.ribbonSheetOpen);
  return shown ? [command, tabCue(tab)] : [tabCue(tab)];
}

/**
 * A choice in a select: from the value it holds now to `to`, named by the select's own labels.
 * The option to pick takes the ring while the list is open.
 */
function choice<V extends string>(
  select: string,
  field: MessageKey,
  options: readonly { value: V; label: MessageKey }[],
  now: V | undefined,
  to: V,
): Cue[] {
  const label = (value: V | undefined) => options.find((o) => o.value === value)?.label;
  const from = label(now);
  const target = label(to)!;
  const say: Say = from
    ? { key: 'tutorial.row.choose', params: { field, from, to: target }, spoken: 'tutorial.row.chooseSpoken' }
    : { key: 'tutorial.row.chooseValue', params: { field, to: target } };
  return [{ target: `${select}-${to}`, say }, { target: select, say }];
}

const BOOK_OPTIONS = open('btn-more-typeset-options', 'typeset.bookOptions');
const IMPOSE_OPTIONS = open('ribbon-impose-options', 'impose.optionsButton');

const COMPILE_EQUALS = ['ribbon-compile-book', 'inspector-compile-btn'] as const;

/** Compile the book: the ribbon and the Inspector's not-compiled card do exactly the same. */
function compile(target: (typeof COMPILE_EQUALS)[number]): Cue {
  return press(target, 'typeset.compileBook', COMPILE_EQUALS.filter((t) => t !== target));
}

/** Compare the two compiled layouts. A Check preview, a pending reflow, or an unrelated
 * override must never light up a chapter. A revisit with no short pages has no changes. */
export function changedEndings(
  starter: TutorialSlice,
  s: Pick<TutorialSlice, 'diagnostics' | 'volumeSettings' | 'compileState' | 'typographyPending'>,
) {
  const before = starter.diagnostics?.short_trailing_pages;
  const after = s.diagnostics?.short_trailing_pages;
  if (!before || !after || after.length >= before.length || !isCompileCurrent(s)) return;
  // A new short chapter belongs to a different layout. The previous adjustment
  // cannot explain that result or tell us which chapter to inspect.
  if (after.length) {
    const original = new Set(before.map((p) => p.node_id));
    if (after.some((p) => !original.has(p.node_id))) return;
  }
  const prior = starter.volumeSettings?.layout.chapter_overrides;
  const saved = s.volumeSettings?.layout.chapter_overrides;
  const remaining = new Set(after.map((p) => p.node_id));
  const chapters = before.flatMap(({ node_id: id }) => {
    const change = saved?.[id];
    if (remaining.has(id) || !change) return [];
    return change.leading_delta_pt !== (prior?.[id]?.leading_delta_pt ?? 0) ||
      change.tracking_em !== (prior?.[id]?.tracking_em ?? 0) ? [id] : [];
  });
  if (chapters.length) return { before: before.length, after: after.length, chapters };
}

/**
 * The `impose` and `export` steps and the finish card need the full guide, which the Craft
 * Inspector folds into a card pinned above it.
 */
function closeInspector(get: () => StudioStore) {
  if (get().inspectorOpen) get().setInspectorOpen(false);
}

/** Compiles when the shown diagnostics are missing or stale; the steps from `inspect` on read them. */
async function ensureCompiled(get: () => StudioStore) {
  const s = get();
  if (s.compileState !== 'ready' || s.diagnostics === null) {
    await s.compileActiveVolume({ preservePage: true });
  }
}

// Closing the Inspector or a section changes what to ask for and where to point alike.
function inspectorCues(
  section: 'trailing' | 'widows',
  targets?: (s: TutorialSlice) => readonly Cue[],
): (s: TutorialSlice, env: RingEnv) => readonly Cue[] {
  const tab = open(`inspector-tab-${section}`, section === 'widows' ? 'inspector.tab.widows' : 'inspector.tab.trailing');
  return (s, env) => {
    if (section === 'widows' && targets && s.volumeSettings?.layout.widow_orphan_control) return guardCues(s, env, false);
    if (!s.inspectorOpen) return [cue('status-inspector-toggle', 'tutorial.row.openInspector')];
    if (!s.diagnostics) return [compile('inspector-compile-btn')];
    return targets && s.inspectorOpenSections.includes(section) ? targets(s) : [tab];
  };
}

/** A row link in an Inspector list: what it shows, then a click on its own label once the ring finds it. */
function rowLink(target: string, key: MessageKey): Cue {
  return { target, say: { key }, named: 'tutorial.row.press' };
}

function showsFinding(s: TutorialSlice, findings: readonly { page: number }[]): boolean {
  if (s.canvasView !== 'spread' || !s.diagnostics || !isCompileCurrent(s)) return false;
  const total = s.diagnostics.total_pages;
  const shown = spreadStart(s.activeSpreadPage, total);
  return findings.some((p) => spreadStart(p.page, total) === shown);
}

// Findings arrive in reading order. Earlier edits can leave extra widows before the
// spread where the reader can compare both kinds of break at once.
function breakIndex(diagnostics: TutorialSlice['diagnostics']) {
  if (!diagnostics) return 0;
  const { widows_and_orphans: issues, total_pages: pages } = diagnostics;
  const pair = issues.findIndex((line, i) => {
    const next = issues[i + 1];
    return next && line.kind !== next.kind && spreadStart(line.page, pages) === spreadStart(next.page, pages);
  });
  return Math.max(0, pair);
}

export function breakExamples(diagnostics: NonNullable<TutorialSlice['diagnostics']>, page: number) {
  const { widows_and_orphans: issues, total_pages: pages } = diagnostics;
  const onSpread = (at: number) => issues.filter((line) => spreadStart(line.page, pages) === spreadStart(at, pages));
  const current = onSpread(page);
  if (current.length || !issues.length) return current;
  return onSpread(issues[breakIndex(diagnostics)].page);
}

/** Keep the affected spread in view across both compiles of the page-break comparison. */
export function comparingPageBreaks(tutorialStep: number | null): boolean {
  return tutorialStep !== null && STEPS[tutorialStep]?.id === 'inspect';
}

function guardCues(s: TutorialSlice, env: RingEnv, enabled: boolean): readonly Cue[] {
  const ready = s.volumeSettings?.layout.widow_orphan_control === enabled;
  const toggle = cue('switch-widow-control', enabled ? 'tutorial.row.enableWidowControl' : 'tutorial.row.disableWidowControl',
    { value: 'typeset.widowControl' });
  return ribbonCommand(s, env, 'design', ready ? compile('ribbon-compile-book') : toggle);
}

// The core chooses which face carries the centre fold. A one-sided print pass can omit it.
export function sewingExample(s: TutorialSlice, m: SampleManifest = SAMPLE_MANIFEST): number | null {
  const imposed = selectCurrentSheets(s);
  if (!imposed?.plan) return null;
  const { plan, imposition: spec, imposition_summary: summary } = imposed;
  const center = plan.sheets_per_sig[0];
  if (!center || spec.sewing_marks.mode !== m.expected.sewingMode) return null;
  const face = summary.centerfold_is_back ? 'back' : 'front';
  if (spec.duplex_mode === (face === 'back' ? 'fronts_only' : 'backs_only')) return null;
  return encodeOutputSide(center, face, plan.total_sheets, spec.duplex_mode, spec.reverse_manual_backs);
}

/** Put the evidence on screen as soon as Sheets opens, including a direct jump to Download. */
export function showSewingMarks(s: StudioStore, m: SampleManifest) {
  if (!selectCurrentSheets(s)?.plan) return;
  const side = sewingExample(s, m);
  if (s.canvasView !== 'imposed') s.switchCanvasView('imposed', { syncPosition: side === null });
  if (side !== null && side !== s.activeSheetIndex) s.setActiveSheetIndex(side);
}

function sheetsRequested(s: TutorialSlice, { starter }: CheckContext): boolean {
  const request = s.exportPreflight;
  return (request?.kind === 'imposed' && !request.delivery) ||
    s.exportedImposedPdfCount > starter.exportedImposedPdfCount;
}

/** The paragraph whose quotes the `quotes` step compares, once Smart Typography curled them. */
function quoteCues(s: TutorialSlice, { starter, latched, manifest }: CueContext): readonly ChangeCue[] {
  const first = firstChapterId(s);
  if (latched < 1 || first === null || !quoteExample(starter.activeChapter, s.activeChapter, true)) return [];
  const block = manifest.targets.markerBlock + 1;
  const before = starter.activeChapter?.blocks.find((b) => b.index === block)?.text;
  return [{ key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: first, block }, ...(before ? { before } : {}) }];
}

/** The first printed page number, once the book is typeset with the numbers set. */
function folioCues(s: TutorialSlice, { done }: CueContext): readonly ChangeCue[] {
  const folio = s.diagnostics?.first_folio;
  if (!done || !folio || !isCompileCurrent(s)) return [];
  return [{ key: 'folio', kind: 'folio', mode: 'here', anchor: { page: folio.page, bounds: folio.bounds } }];
}

/** Where each isolated line the learner saw printed, once the guard has put it back. */
function breakCues(s: TutorialSlice, { seenBreaks }: CueContext): readonly ChangeCue[] {
  const issues = s.diagnostics?.widows_and_orphans;
  if (!s.volumeSettings?.layout.widow_orphan_control || !issues || !isCompileCurrent(s)) return [];
  const remaining = new Set(issues.map((line) => `${line.kind}-${line.page}`));
  const pages = s.diagnostics?.total_pages ?? 0;
  // A page past the guarded book's end no longer prints, so no mark has a page to sit on.
  return seenBreaks.flatMap(({ kind, page, bounds }) => {
    const key = `${kind}-${page}`;
    return bounds && page <= pages && !remaining.has(key) ? [{ key, kind, mode: 'gone' as const, anchor: { page, bounds } }] : [];
  });
}

/**
 * Before Tighten, the short pages and their lines. After it, where each fixed chapter's lines
 * went: an old page left blank keeps a mark on the lines that are gone; otherwise the old page
 * now shows other text, so the mark moves to the page the chapter now ends on.
 */
function endingCues(s: TutorialSlice, { starter, latched }: CueContext): readonly ChangeCue[] {
  const fixed = changedEndings(starter, s);
  if (fixed) {
    return movedEndings(starter, s, fixed).map(({ nodeId, chapter, from, to, blank, lines, bounds }): ChangeCue => {
      const facts = { lines, from, to };
      return blank
        ? { key: `ending-${nodeId}`, kind: 'ending_moved', mode: 'gone', anchor: { page: from, ...(bounds ? { bounds } : {}) }, facts }
        : { key: `ending-${nodeId}`, kind: 'ending_moved', mode: 'here', anchor: { page: to }, facts, chapter };
    });
  }
  if (latched < 2 || !isCompileCurrent(s)) return [];
  return (s.diagnostics?.short_trailing_pages ?? []).flatMap(({ node_id: id, page, bounds, trailing_lines: lines }) =>
    bounds ? [{ key: `short-${id}`, kind: 'short_page' as const, mode: 'here' as const, anchor: { page, bounds }, facts: { lines } }] : []);
}

export const STEPS: readonly TutorialStep[] = [
  {
    id: 'spreads',
    title: 'tutorial.step.spreads.title',
    body: 'tutorial.step.spreads.body',
    teaches: ['spread', 'text_view'],
    requires: [],
    // Both page counters start at 1 with no position carried over from another view, so a return
    // from the `edit` step cannot leave a page turn pending that ticks the first row by itself.
    // Setting a page counts as the reader's own navigation. A book still on its opening spread is
    // left alone, so its first Typeset shows the title page.
    starter: async (get) => {
      const { canvasView, activeSpreadPage, previewSpreadPage } = get();
      const elsewhere = canvasView !== 'spread';
      get().switchCanvasView('spread', { syncPosition: false });
      if (elsewhere || activeSpreadPage !== 1) get().setActiveSpreadPage(1);
      if (elsewhere || previewSpreadPage !== 1) get().setPreviewSpreadPage(1);
    },
    rows: [
      {
        id: 'spreads.turnPage',
        // An uncompiled book turns pages in Quick Preview, a compiled one in its spreads.
        done: (s, { starter }) =>
          s.activeSpreadPage !== starter.activeSpreadPage ||
          s.previewSpreadPage !== starter.previewSpreadPage,
        cues: (s) => [s.canvasView === 'spread'
          ? cue('btn-next-spread', 'tutorial.row.turnPage')
          : open('view-mode-spread', 'topbar.viewSpread')],
      },
    ],
  },
  {
    id: 'edit',
    changesBook: true,
    // No change cue: the learner edits the paragraph in place, and the result quotes the removed word.
    title: 'tutorial.step.edit.title',
    body: 'tutorial.step.edit.body',
    teaches: ['paragraph_edit'],
    requires: ['text_view'],
    // Show the mistake on the page before asking the reader to open Text.
    starter: async (get) => {
      get().switchCanvasView('spread', { syncPosition: false });
      const first = firstChapterId(get());
      if (first !== null) await get().selectNode(first, false);
    },
    rows: [
      {
        id: 'edit.fixParagraph',
        done: (s, { manifest }) => markerRemoved(s, manifest),
        // Reading another chapter does not undo the saved fix. A text revision needs fresh proof.
        recheck: (s, previous) =>
          s.activeChapter?.node_id === firstChapterId(s) ||
          s.structure?.review_version !== previous.structure?.review_version,
        cues: (s, { practice, touch, marker }) => {
          const openText = marker
            ? cue('view-mode-edit', 'tutorial.row.openText', { name: 'topbar.viewEdit' })
            : open('view-mode-edit', 'topbar.viewEdit');
          if (s.canvasView !== 'edit') return [openText];
          const first = firstChapterId(s);
          if (first === null) return [{ ...openText, target: null }];
          const suffix = `${first}-${SAMPLE_MANIFEST.targets.markerBlock}`;
          const restore = 'tutorial.restoreParagraph';
          switch (practice ?? paragraphPhase(s, SAMPLE_MANIFEST)) {
            case 'chapter': {
              const back = (target: string) => cue(target, 'tutorial.row.openChapter');
              return [back(`tree-node-${first}`), open('left-tab-literary', 'pane.literary'), back('toggle-left-pane')];
            }
            case 'remove': return [marker
              ? cue(`block-editor-${suffix}`, touch ? 'edit.removeMeHint' : 'tutorial.deleteSelection')
              : cue(`block-editor-${suffix}`, 'tutorial.step.edit.body')];
            case 'wrong': return [marker
              ? { ...cue('tutorial-restore-paragraph', 'tutorial.wrongEdit', { command: restore }), named: 'tutorial.wrongEdit' }
              : press('tutorial-restore-paragraph', restore)];
            case 'save':
            case 'saving': return [press(`save-block-${suffix}`, 'common.apply')];
            case 'undo': return [press('btn-undo', 'topbar.undo')];
            case 'lost': return [{ ...cue('skip', 'tutorial.paragraphLost', { command: 'tutorial.skip' }), named: 'tutorial.paragraphLost' }];
            default: return [{ ...openText, target: null }];
          }
        },
      },
    ],
  },
  {
    id: 'quotes',
    changesBook: true,
    title: 'tutorial.step.quotes.title',
    body: 'tutorial.step.quotes.body',
    teaches: ['ribbon_tab', 'smart_typography'],
    requires: ['text_view'],
    changeCues: quoteCues,
    // The quotation to compare sits in the first chapter, in whichever view the reader is in.
    starter: async (get) => {
      const first = firstChapterId(get());
      if (first !== null && get().activeChapter?.node_id !== first) await get().selectNode(first, false);
    },
    rows: [
      {
        id: 'quotes.applySmart',
        // Curled quotes in the first chapter's passage show the result, also when the learner
        // comes back. A pass made on this visit counts too while Undo has not taken it back below
        // the visit's start: rules turned off, words added before the quotation or another chapter
        // can leave no curled passage to see. The bundled book starts with straight quotes.
        done: (s, { starter }) => curledPassage(s) ||
          (s.smartTypographyCount > starter.smartTypographyCount && undoDepth(s) > undoDepth(starter)),
        recheck: (s, previous) => undoDepth(s) < undoDepth(previous),
        cues: (s, env) =>
          s.activeModal?.kind === 'proofing' && s.activeModal.tool === 'smart' && s.canvasView === 'edit'
            ? [{
                ...cue('btn-smart-apply', 'tutorial.row.compare', {
                  now: 'edit.resultViewNow', after: 'edit.resultViewAfter', command: 'edit.applySmart',
                }),
                named: 'tutorial.row.compare',
              }]
            : ribbonCommand(s, env, 'manuscript', open('ribbon-smart-typography', 'edit.smartTypography')),
      },
      {
        id: 'quotes.backToSpread',
        done: (s) => s.canvasView === 'spread',
        cues: () => [cue('view-mode-spread', 'tutorial.row.backToSpread', { name: 'topbar.viewSpread' })],
      },
    ],
  },
  {
    id: 'typeset',
    changesBook: true,
    title: 'tutorial.step.typeset.title',
    body: 'tutorial.step.typeset.body',
    teaches: ['book_options', 'running_head', 'compile'],
    requires: ['ribbon_tab'],
    changeCues: folioCues,
    // Undo and Redo drop the compile. Back to a step whose page numbers are set shows its result.
    starter: async (get, m) => {
      if (get().volumeSettings?.layout.page_number_position === m.expected.pageNumberPosition) await ensureCompiled(get);
    },
    rows: [
      {
        id: 'typeset.openBookOptions',
        done: (s) => s.activeModal?.kind === 'bookOptions',
        cues: (s, env) => ribbonCommand(s, env, 'design', BOOK_OPTIONS),
      },
      {
        id: 'typeset.setPageNumbers',
        recheck: true,
        done: (s, { manifest }) =>
          s.volumeSettings?.layout.page_number_position === manifest.expected.pageNumberPosition,
        cues: (s, env) =>
          s.activeModal?.kind === 'bookOptions'
            ? [
                ...choice('select-page-number-position', 'typeset.pageNumberPosition', PAGE_NUMBER_POSITIONS,
                  s.volumeSettings?.layout.page_number_position, SAMPLE_MANIFEST.expected.pageNumberPosition),
                open('options-section-heads', 'bookOpt.sectionRunningHeads'),
              ]
            : ribbonCommand(s, env, 'design', BOOK_OPTIONS),
      },
      {
        // A layout change clears `diagnostics`, so diagnostics present after row 2 latched come
        // from a compile of the current layout.
        id: 'typeset.compile',
        recheck: true,
        done: (s) => s.activeModal === null && isCompileCurrent(s),
        cues: (s, env) =>
          s.activeModal?.kind === 'bookOptions'
            ? [press('book-options-close', 'common.close')]
            : ribbonCommand(s, env, 'design', compile('ribbon-compile-book')),
      },
    ],
  },
  {
    id: 'inspect',
    changesBook: true,
    title: 'tutorial.step.inspect.title',
    body: 'tutorial.step.inspect.body',
    teaches: ['craft_inspector', 'widows_orphans'],
    requires: ['compile'],
    changeCues: breakCues,
    starter: async (get) => {
      closeInspector(get);
      // Keep findings collapsed on first open so the learner can locate each section.
      get().setInspectorSections([]);
      if (get().canvasView !== 'spread') get().switchCanvasView('spread');
      get().setActiveSpreadPage(1);
      await ensureCompiled(get);
    },
    rows: [
      {
        id: 'inspect.openInspector',
        done: (s) => s.inspectorOpen,
        cues: () => [cue('status-inspector-toggle', 'tutorial.row.openInspector')],
      },
      {
        id: 'inspect.expandWidows',
        cues: inspectorCues('widows'),
        done: (s) => s.inspectorOpen && s.inspectorOpenSections.includes('widows'),
      },
      {
        // The sample opens with the guard off. An older copy, or a learner who turned it on,
        // is asked to turn it off here first.
        id: 'inspect.showBreak',
        done: (s) => {
          const issues = s.diagnostics?.widows_and_orphans;
          // A different font or prior edits can leave this list empty even with the guard off.
          return s.volumeSettings?.layout.widow_orphan_control === false && isCompileCurrent(s) &&
            !!issues && (!issues.length || showsFinding(s, issues));
        },
        cues: inspectorCues('widows', (s) => {
          // The list can be capped before the preferred pair in an extensively edited sample.
          const index = breakIndex(s.diagnostics);
          const line = (i: number) => rowLink(`widow-page-${i}`, 'tutorial.row.showBreak');
          return index ? [line(index), line(0)] : [line(0)];
        }),
      },
      {
        id: 'inspect.enableWidowControl',
        recheck: (s) => s.volumeSettings?.layout.widow_orphan_control === false && !s.diagnostics,
        done: (s) => s.volumeSettings?.layout.widow_orphan_control === true && !s.diagnostics,
        cues: (s, env) => guardCues(s, env, true),
      },
      {
        id: 'inspect.compileRestored',
        recheck: true,
        done: (s) => s.volumeSettings?.layout.widow_orphan_control === true && isCompileCurrent(s),
        cues: (s, env) => guardCues(s, env, true),
      },
    ],
  },
  {
    id: 'endings',
    changesBook: true,
    title: 'tutorial.step.endings.title',
    body: 'tutorial.step.endings.body',
    teaches: ['short_trailing_page', 'tighten_spacing'],
    requires: ['compile', 'craft_inspector'],
    changeCues: endingCues,
    starter: async (get) => {
      if (get().canvasView !== 'spread') get().switchCanvasView('spread');
      await ensureCompiled(get);
    },
    rows: [
      {
        id: 'endings.expandTrailing',
        cues: inspectorCues('trailing'),
        done: (s) => s.inspectorOpen && s.inspectorOpenSections.includes('trailing'),
      },
      {
        id: 'endings.showShortPage',
        done: (s) => showsFinding(s, s.diagnostics?.short_trailing_pages ?? []),
        cues: inspectorCues('trailing', (s) => {
          const first = s.diagnostics?.short_trailing_pages[0];
          return first
            ? [rowLink(`trailing-page-${first.node_id}`, 'tutorial.row.showShortPage')]
            : [open('inspector-tab-trailing', 'inspector.tab.trailing')];
        }),
      },
      {
        id: 'endings.previewTighten',
        // A preview made in this visit that resolves at least one chapter.
        done: (s, { starter }) => {
          const report = s.inspectorNudgeState?.report;
          return (
            report !== undefined &&
            report !== starter.inspectorNudgeState?.report &&
            report.dry_run &&
            report.actions.some((a) => a.resolved)
          );
        },
        cues: inspectorCues('trailing', () => [press('inspector-nudge-preview', 'inspector.nudgePreview')]),
      },
      {
        id: 'endings.tightenSpacing',
        recheck: true,
        done: (s, { starter }) => {
          if (!isCompileCurrent(s) || !s.diagnostics) return false;
          // A revisit can already be clear. A partial fix must affect a chapter we inspected.
          return s.diagnostics.short_trailing_pages.length === 0 || changedEndings(starter, s) !== undefined;
        },
        cues: inspectorCues('trailing', () => [press('inspector-nudge-apply-previewed', 'inspector.nudgeApply')]),
        completesStep: true,
      },
    ],
  },
  {
    id: 'impose',
    changesBook: true,
    // No change cue: the result turns the sheet showing the sewing marks into view and draws its fold guides.
    title: 'tutorial.step.impose.title',
    body: 'tutorial.step.impose.body',
    teaches: ['signature', 'sewing_marks', 'imposition'],
    requires: ['ribbon_tab', 'compile'],
    starter: async (get, m, isCurrent) => {
      closeInspector(get);
      // Sheets that already carry the step's marks are its result, so a revisit keeps them in view,
      // imposed again if Undo and Redo dropped them.
      const marked = get().volumeSettings?.imposition.sewing_marks.mode === m.expected.sewingMode;
      if (get().canvasView === 'imposed' && !marked) get().switchCanvasView('spread');
      await ensureCompiled(get);
      if (marked && isCurrent() && get().canvasView === 'imposed' && !selectCurrentSheets(get())) {
        await get().imposeActiveVolume();
      }
    },
    rows: [
      {
        id: 'impose.openImposeOptions',
        done: (s) => s.activeModal?.kind === 'imposeOptions',
        cues: (s, env) => ribbonCommand(s, env, 'print', IMPOSE_OPTIONS),
      },
      {
        id: 'impose.setSewingMarks',
        recheck: true,
        done: (s, { manifest }) =>
          s.volumeSettings?.imposition.sewing_marks.mode === manifest.expected.sewingMode,
        cues: (s, env) =>
          s.activeModal?.kind === 'imposeOptions'
            ? [
                ...choice('select-sewing-mode', 'impose.sewingMarks', SEWING_MODES,
                  s.volumeSettings?.imposition.sewing_marks.mode, SAMPLE_MANIFEST.expected.sewingMode),
                open('options-section-marks', 'impose.section.marks'),
              ]
            : ribbonCommand(s, env, 'print', IMPOSE_OPTIONS),
      },
      {
        id: 'impose.imposeSheets',
        recheck: true,
        done: (s) =>
          s.activeModal === null &&
          isImposedViewCurrent(s) &&
          s.imposedOutput?.imposition.sewing_marks.mode === s.volumeSettings?.imposition.sewing_marks.mode,
        cues: (s, env) =>
          s.activeModal?.kind === 'imposeOptions'
            ? [press('impose-options-close', 'common.close')]
            : ribbonCommand(s, env, 'print', press('ribbon-impose-view', 'impose.imposeAndView', ['btn-impose-from-canvas'])),
      },
    ],
  },
  {
    id: 'export',
    title: 'tutorial.step.export.title',
    body: 'tutorial.step.search.body',
    bodyTouch: 'tutorial.step.search.bodyTouch',
    teaches: ['search', 'export_notes'],
    requires: ['ribbon_tab', 'imposition', 'craft_inspector'],
    starter: async (get, m, isCurrent) => {
      closeInspector(get);
      await ensureCompiled(get);
      if (!isCurrent()) return;
      const imposed = selectCurrentSheets(get()) ?? (await get().imposeActiveVolume());
      if (!isCurrent()) return;
      if (imposed) showSewingMarks(get(), m);
    },
    rows: [
      {
        id: 'export.open',
        recheck: true,
        done: (s, ctx) => s.activeModal?.kind === 'commandPalette' || sheetsRequested(s, ctx),
        // A different PDF's confirmation blocks Search. Only point at its safe dismissal.
        cues: (s) => [s.exportPreflight
          ? cue('preflight-dismiss', 'tutorial.row.closeOtherReview', { command: 'palette.cmd.downloadSheets.label' })
          : cue('btn-command-palette', 'tutorial.row.openSearch')],
      },
      {
        id: 'export.chooseCommand',
        recheck: true,
        done: sheetsRequested,
        cues: () => [
          press('palette-item-download-sheets', 'palette.cmd.downloadSheets.label'),
          cue('command-palette-input', 'tutorial.row.typeQuery', { value: 'sig.pdf' }),
        ],
      },
      {
        id: 'export.downloadAnyway',
        done: (s, { starter }) => s.exportedImposedPdfCount > starter.exportedImposedPdfCount,
        cues: () => [cue('preflight-download-anyway', 'tutorial.row.checkPrint', { command: 'common.download' })],
      },
    ],
  },
];

export interface RowProgress {
  latched: number;
  /** Unticked rows bypassed by a result that completed the lesson directly. */
  skipped: readonly number[];
}

/** Resume at the first lost result, or the first bypassed action if its shortcut was undone. */
export function checkRows(
  step: TutorialStep,
  progress: RowProgress,
  s: TutorialSlice,
  ctx: CheckContext,
  previous: TutorialSlice = s,
): RowProgress {
  const earned = (id: string) => step.rows.some((row, i) => row.id === id &&
    i < progress.latched && !progress.skipped.includes(i));
  let from = progress.latched;
  for (let i = 0; i < from; i += 1) {
    const row = step.rows[i];
    if ((row.recheck === true || row.recheck?.(s, previous, earned)) && !row.done(s, ctx)) {
      from = Math.min(i, progress.skipped[0] ?? i);
      break;
    }
  }
  const latched = latchRows(step, from, s, ctx);
  if (latched === progress.latched) return progress;
  return { latched, skipped: rowsSkipped(step, from, s, ctx) };
}

/**
 * Rows latch in order: from `latched` on, each row that passes ticks, and the first one that
 * does not stops the walk, unless the last row can complete
 * the step. Returns the new latched count, never lower than `latched`.
 */
export function latchRows(
  step: TutorialStep,
  latched: number,
  s: TutorialSlice,
  ctx: CheckContext,
): number {
  const n = walkRows(step, latched, s, ctx);
  return n < step.rows.length && completedBy(step, s, ctx) ? step.rows.length : n;
}

/**
 * The rows a `completesStep` row passed over when it completed the step from `latched`: those
 * that never passed. Empty when the rows passed in order.
 */
export function rowsSkipped(
  step: TutorialStep,
  latched: number,
  s: TutorialSlice,
  ctx: CheckContext,
): number[] {
  const n = walkRows(step, latched, s, ctx);
  if (n >= step.rows.length || !completedBy(step, s, ctx)) return [];
  const skipped: number[] = [];
  for (let i = n; i < step.rows.length - 1; i += 1) if (!step.rows[i].done(s, ctx)) skipped.push(i);
  return skipped;
}

function walkRows(step: TutorialStep, latched: number, s: TutorialSlice, ctx: CheckContext): number {
  let n = Math.max(0, Math.min(latched, step.rows.length));
  while (n < step.rows.length && step.rows[n].done(s, ctx)) n += 1;
  return n;
}

function completedBy(step: TutorialStep, s: TutorialSlice, ctx: CheckContext): boolean {
  const last = step.rows[step.rows.length - 1];
  return !!last?.completesStep && last.done(s, ctx);
}
