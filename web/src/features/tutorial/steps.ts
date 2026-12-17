import { isCompileCurrent, isImposedViewCurrent, selectCurrentSheets } from '@/state/store/helpers';
import { encodeOutputSide, spreadStart } from '@/features/canvas/spreadMath';
import type { ChapterView } from '@/client/types';
import type { MessageKey } from '@/i18n';
import type { RibbonTabId, StudioStore } from '@/state/studioStore';
import { draftLostTarget } from '@/state/store/textWrites';
import { hasTypographicQuotes } from './editEvidence';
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
  | 'rightToolPanel'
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

export interface RingEnv {
  /** Portrait phone: ribbon commands live in a tab sheet that opens from the ribbon tab. */
  phone: boolean;
  practice?: ParagraphPhase;
}

export interface TutorialRow {
  /** Stable id, `<step>.<row>`. */
  id: string;
  label: MessageKey;
  /** Placeholders filled from studio keys, so a renamed control renames the row. */
  labelParams?: Readonly<Record<string, MessageKey>>;
  /** The action needed to reach this control when its dialog, panel or section is closed. */
  reopen?: (s: TutorialSlice) => MessageKey | null;
  /** Reads store state only, never click counts. */
  done: (s: TutorialSlice, ctx: CheckContext) => boolean;
  /** Events stay earned. A required result must still pass while the lesson is open. */
  recheck?: true | ((
    s: TutorialSlice,
    previous: TutorialSlice,
    earned: (id: string) => boolean,
  ) => boolean);
  /**
   * Target names in order of preference. The ring waits when a visible control is busy.
   * For a control behind an open modal it points at the modal's exit.
   */
  ring: (s: TutorialSlice, env: RingEnv) => readonly string[];
  /** The last row may bypass actions made impossible by its result. */
  completesStep?: true;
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
  /**
   * Puts the studio where the step begins. Runs on arrival (also when the learner jumps to the
   * step), before the `starter` snapshot is taken. Changes views, inspector sections and compiled
   * or imposed output only, never a book setting. An open dialog stays open; the ring then sits
   * on its exit. After each `await` it changes nothing more once `isCurrent()` is false: the
   * learner left the step or another book opened meanwhile.
   */
  starter: (get: () => StudioStore, m: SampleManifest, isCurrent: () => boolean) => Promise<void>;
}

export function firstChapterId(s: Pick<StudioStore, 'structure'>): number | null {
  return s.structure?.volumes[0]?.first_node ?? s.structure?.tree[0]?.id ?? null;
}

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

/** A ribbon command, or its tab until the tab (on a phone, the tab's sheet) shows it. */
function ribbonCommand(
  s: TutorialSlice,
  env: RingEnv,
  tab: RibbonTabId,
  testId: string,
): readonly string[] {
  const shown = s.ribbonTab === tab && (!env.phone || s.ribbonSheetOpen);
  return shown ? [testId, `ribbon-tab-${tab}`] : [`ribbon-tab-${tab}`];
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
 * Steps 6 and 7 and the finish card need the full guide, which the Craft Inspector folds into a
 * card pinned above it.
 */
function closeInspector(get: () => StudioStore) {
  if (get().inspectorOpen) get().setInspectorOpen(false);
}

/** Compiles when the shown diagnostics are missing or stale; steps 4 to 7 read them. */
async function ensureCompiled(get: () => StudioStore) {
  const s = get();
  if (s.compileState !== 'ready' || s.diagnostics === null) {
    await s.compileActiveVolume({ preservePage: true });
  }
}

// Closing the Inspector or a section changes both what to ask for and where to point.
function inspectorAction(
  section: 'trailing' | 'widows',
  targets?: (s: TutorialSlice) => readonly string[],
): Pick<TutorialRow, 'reopen' | 'labelParams' | 'ring'> {
  const tab = [`inspector-tab-${section}`];
  const next = (s: TutorialSlice): { label: MessageKey; targets: readonly string[] } | null => {
    if (!s.inspectorOpen) return { label: 'tutorial.row.openInspector', targets: ['status-inspector-toggle'] };
    if (!s.diagnostics) return { label: 'typeset.compileBook', targets: ['inspector-compile-btn'] };
    if (targets && !s.inspectorOpenSections.includes(section)) {
      return { label: 'tutorial.row.expandTrailing', targets: tab };
    }
    return null;
  };
  const needsGuardOff = (s: TutorialSlice) =>
    section === 'widows' && targets && s.volumeSettings?.layout.widow_orphan_control;
  return {
    labelParams: {
      section: section === 'widows' ? 'inspector.tab.widows' : 'inspector.tab.trailing',
      field: 'typeset.widowControl',
    },
    reopen: (s) => needsGuardOff(s) ? 'tutorial.row.disableWidowControl' : next(s)?.label ?? null,
    ring: (s, env) => needsGuardOff(s) ? guardRing(s, env, false) : next(s)?.targets ?? targets?.(s) ?? tab,
  };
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

function guardRing(s: TutorialSlice, env: RingEnv, enabled: boolean): readonly string[] {
  const ready = s.volumeSettings?.layout.widow_orphan_control === enabled;
  return ribbonCommand(s, env, 'typeset', ready ? 'ribbon-compile-book' : 'switch-widow-control');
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

export const STEPS: readonly TutorialStep[] = [
  {
    id: 'spreads',
    title: 'tutorial.step.spreads.title',
    body: 'tutorial.step.spreads.body',
    teaches: ['spread', 'text_view'],
    requires: [],
    // Both page counters start at 1 with no position carried over from Text view, so a return
    // from step 2 cannot leave a page turn pending that ticks the first row by itself.
    starter: async (get) => {
      get().switchCanvasView('spread', { syncPosition: false });
      get().setActiveSpreadPage(1);
      get().setPreviewSpreadPage(1);
    },
    rows: [
      {
        id: 'spreads.turnPage',
        label: 'tutorial.row.turnPage',
        // An uncompiled book turns pages in Quick Preview, a compiled one in its spreads.
        done: (s, { starter }) =>
          s.activeSpreadPage !== starter.activeSpreadPage ||
          s.previewSpreadPage !== starter.previewSpreadPage,
        ring: (s) => (s.canvasView === 'spread' ? ['btn-next-spread'] : ['view-mode-spread']),
      },
    ],
  },
  {
    id: 'edit',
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
        label: 'edit.removeMeHint',
        done: (s, { manifest }) => markerRemoved(s, manifest),
        // Reading another chapter does not undo the saved fix. A text revision needs fresh proof.
        recheck: (s, previous) =>
          s.activeChapter?.node_id === firstChapterId(s) ||
          s.structure?.review_version !== previous.structure?.review_version,
        ring: (s, { practice }) => {
          if (s.canvasView !== 'edit') return ['view-mode-edit'];
          const first = firstChapterId(s);
          if (first === null) return [];
          const suffix = `${first}-${SAMPLE_MANIFEST.targets.markerBlock}`;
          switch (practice ?? paragraphPhase(s, SAMPLE_MANIFEST)) {
            case 'chapter': return [`tree-node-${first}`, 'left-tab-literary', 'toggle-left-pane'];
            case 'remove': return [`block-editor-${suffix}`];
            case 'wrong': return ['tutorial-restore-paragraph'];
            case 'save': return [`save-block-${suffix}`];
            case 'undo': return ['btn-undo'];
            case 'lost': return ['skip'];
            default: return [];
          }
        },
      },
    ],
  },
  {
    id: 'quotes',
    title: 'tutorial.step.quotes.title',
    body: 'tutorial.step.quotes.body',
    teaches: ['ribbon_tab', 'smart_typography'],
    requires: ['text_view'],
    // The quotation to compare sits in the first chapter, in whichever view the reader is in.
    starter: async (get) => {
      const first = firstChapterId(get());
      if (first !== null && get().activeChapter?.node_id !== first) await get().selectNode(first, false);
    },
    rows: [
      {
        id: 'quotes.applySmart',
        label: 'tutorial.row.openSmart',
        labelParams: { tool: 'edit.smartTypography', tab: 'ribbon.tab.edit' },
        // A finished lesson leaves nothing to apply, so curled quotes count when the learner
        // comes back. The bundled book starts with straight quotes and needs a pass.
        done: (s, { starter }) =>
          s.smartTypographyCount > starter.smartTypographyCount || hasTypographicQuotes(s.activeChapter),
        ring: (s, env) =>
          s.rightToolPanel === 'smart' && s.canvasView === 'edit'
            ? ['btn-smart-apply']
            : ribbonCommand(s, env, 'edit', 'ribbon-smart-typography'),
      },
      {
        id: 'quotes.backToSpread',
        label: 'tutorial.row.backToSpread',
        done: (s) => s.canvasView === 'spread',
        ring: () => ['view-mode-spread'],
      },
    ],
  },
  {
    id: 'typeset',
    title: 'tutorial.step.typeset.title',
    body: 'tutorial.step.typeset.body',
    teaches: ['book_options', 'compile'],
    requires: ['ribbon_tab'],
    starter: async () => {},
    rows: [
      {
        id: 'typeset.openBookOptions',
        label: 'tutorial.row.openBookOptions',
        done: (s) => s.activeModal?.kind === 'bookOptions',
        ring: (s, env) => ribbonCommand(s, env, 'typeset', 'btn-more-typeset-options'),
      },
      {
        id: 'typeset.setPageNumbers',
        recheck: true,
        label: 'tutorial.row.setPageNumbers',
        reopen: (s) => s.activeModal?.kind === 'bookOptions' ? null : 'tutorial.row.openBookOptions',
        labelParams: { field: 'typeset.pageNumberPosition', value: 'typeset.pageNumberBottomOuter' },
        done: (s, { manifest }) =>
          s.volumeSettings?.layout.page_number_position === manifest.expected.pageNumberPosition,
        ring: (s, env) =>
          s.activeModal?.kind === 'bookOptions'
            ? ['select-page-number-position', 'options-section-heads']
            : ribbonCommand(s, env, 'typeset', 'btn-more-typeset-options'),
      },
      {
        // A layout change clears `diagnostics`, so diagnostics present after row 2 latched come
        // from a compile of the current layout.
        id: 'typeset.compile',
        recheck: true,
        label: 'typeset.compileBook',
        done: (s) => s.activeModal === null && isCompileCurrent(s),
        ring: (s, env) =>
          s.activeModal?.kind === 'bookOptions'
            ? ['book-options-close']
            : ribbonCommand(s, env, 'typeset', 'ribbon-compile-book'),
      },
    ],
  },
  {
    id: 'inspect',
    title: 'tutorial.step.inspect.title',
    body: 'tutorial.step.inspect.body',
    teaches: ['craft_inspector', 'widows_orphans'],
    requires: ['compile'],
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
        id: 'inspect.disableWidowControl',
        // Turning protection back on is the goal only after inspecting the unguarded spread.
        recheck: (s, _previous, earned) => !earned('inspect.showBreak') &&
          s.volumeSettings?.layout.widow_orphan_control === true && !s.diagnostics,
        label: 'tutorial.row.disableWidowControl',
        labelParams: { field: 'typeset.widowControl' },
        // The switch moves optimistically before the write retires the old diagnostics.
        done: (s, { starter }) =>
          s.volumeSettings?.layout.widow_orphan_control === false &&
          (!s.diagnostics || (starter.volumeSettings?.layout.widow_orphan_control === false &&
            s.diagnostics === starter.diagnostics)),
        ring: (s, env) => guardRing(s, env, false),
      },
      {
        id: 'inspect.compileBreaks',
        recheck: (_s, _previous, earned) => !earned('inspect.showBreak'),
        label: 'typeset.compileBook',
        done: (s) => s.volumeSettings?.layout.widow_orphan_control === false && isCompileCurrent(s),
        ring: (s, env) => guardRing(s, env, false),
      },
      {
        id: 'inspect.openInspector',
        label: 'tutorial.row.openInspector',
        done: (s) => s.inspectorOpen,
        ring: () => ['status-inspector-toggle'],
      },
      {
        id: 'inspect.expandWidows',
        label: 'tutorial.row.expandTrailing',
        ...inspectorAction('widows'),
        done: (s) => s.inspectorOpen && s.inspectorOpenSections.includes('widows'),
      },
      {
        id: 'inspect.showBreak',
        label: 'tutorial.row.showBreak',
        done: (s) => {
          const issues = s.diagnostics?.widows_and_orphans;
          // A different font or prior edits can leave this list empty even with the guard off.
          return s.volumeSettings?.layout.widow_orphan_control === false && isCompileCurrent(s) &&
            !!issues && (!issues.length || showsFinding(s, issues));
        },
        ...inspectorAction('widows', (s) => {
          // The list can be capped before the preferred pair in an extensively edited sample.
          const index = breakIndex(s.diagnostics);
          return index ? [`widow-page-${index}`, 'widow-page-0'] : ['widow-page-0'];
        }),
      },
      {
        id: 'inspect.enableWidowControl',
        recheck: (s) => s.volumeSettings?.layout.widow_orphan_control === false && !s.diagnostics,
        label: 'tutorial.row.enableWidowControl',
        labelParams: { field: 'typeset.widowControl' },
        done: (s) => s.volumeSettings?.layout.widow_orphan_control === true && !s.diagnostics,
        ring: (s, env) => guardRing(s, env, true),
      },
      {
        id: 'inspect.compileRestored',
        recheck: true,
        label: 'typeset.compileBook',
        done: (s) => s.volumeSettings?.layout.widow_orphan_control === true && isCompileCurrent(s),
        ring: (s, env) => guardRing(s, env, true),
      },
    ],
  },
  {
    id: 'endings',
    title: 'tutorial.step.endings.title',
    body: 'tutorial.step.endings.body',
    teaches: ['short_trailing_page', 'tighten_spacing'],
    requires: ['compile', 'craft_inspector'],
    starter: async (get) => {
      if (get().canvasView !== 'spread') get().switchCanvasView('spread');
      await ensureCompiled(get);
    },
    rows: [
      {
        id: 'endings.expandTrailing',
        label: 'tutorial.row.expandTrailing',
        ...inspectorAction('trailing'),
        done: (s) => s.inspectorOpen && s.inspectorOpenSections.includes('trailing'),
      },
      {
        id: 'endings.showShortPage',
        label: 'tutorial.row.showShortPage',
        done: (s) => showsFinding(s, s.diagnostics?.short_trailing_pages ?? []),
        ...inspectorAction('trailing', (s) => {
          const first = s.diagnostics?.short_trailing_pages[0];
          return first ? [`trailing-page-${first.node_id}`] : ['inspector-tab-trailing'];
        }),
      },
      {
        id: 'endings.previewTighten',
        label: 'inspector.nudgePreview',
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
        ...inspectorAction('trailing', () => ['inspector-nudge-preview']),
      },
      {
        id: 'endings.tightenSpacing',
        recheck: true,
        label: 'inspector.nudgeApply',
        done: (s, { starter }) => {
          if (!isCompileCurrent(s) || !s.diagnostics) return false;
          // A revisit can already be clear. A partial fix must affect a chapter we inspected.
          return s.diagnostics.short_trailing_pages.length === 0 || changedEndings(starter, s) !== undefined;
        },
        ...inspectorAction('trailing', () => ['inspector-nudge-apply-previewed']),
        completesStep: true,
      },
    ],
  },
  {
    id: 'impose',
    title: 'tutorial.step.impose.title',
    body: 'tutorial.step.impose.body',
    teaches: ['signature', 'sewing_marks', 'imposition'],
    requires: ['ribbon_tab', 'compile'],
    starter: async (get) => {
      closeInspector(get);
      if (get().canvasView === 'imposed') get().switchCanvasView('spread');
      await ensureCompiled(get);
    },
    rows: [
      {
        id: 'impose.openImposeOptions',
        label: 'tutorial.row.openImposeOptions',
        done: (s) => s.activeModal?.kind === 'imposeOptions',
        ring: (s, env) => ribbonCommand(s, env, 'impose', 'ribbon-impose-options'),
      },
      {
        id: 'impose.setSewingMarks',
        recheck: true,
        label: 'tutorial.row.setSewingMarks',
        reopen: (s) => s.activeModal?.kind === 'imposeOptions' ? null : 'tutorial.row.openImposeOptions',
        labelParams: { field: 'impose.sewingMarks', value: 'impose.sewingCenter' },
        done: (s, { manifest }) =>
          s.volumeSettings?.imposition.sewing_marks.mode === manifest.expected.sewingMode,
        ring: (s, env) =>
          s.activeModal?.kind === 'imposeOptions'
            ? ['select-sewing-mode', 'options-section-marks']
            : ribbonCommand(s, env, 'impose', 'ribbon-impose-options'),
      },
      {
        id: 'impose.imposeSheets',
        recheck: true,
        label: 'impose.imposeAndView',
        done: (s) =>
          s.activeModal === null &&
          isImposedViewCurrent(s) &&
          s.imposedOutput?.imposition.sewing_marks.mode === s.volumeSettings?.imposition.sewing_marks.mode,
        ring: (s, env) =>
          s.activeModal?.kind === 'imposeOptions'
            ? ['impose-options-close']
            : ribbonCommand(s, env, 'impose', 'ribbon-impose-view'),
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
        label: 'tutorial.row.openSearch',
        labelParams: { command: 'palette.cmd.downloadSheets.label' },
        recheck: true,
        done: (s, ctx) => s.activeModal?.kind === 'commandPalette' || sheetsRequested(s, ctx),
        // A different PDF's confirmation blocks Search. Only point at its safe dismissal.
        reopen: (s) => s.exportPreflight ? 'tutorial.row.closeOtherReview' : null,
        ring: (s) => s.exportPreflight ? ['preflight-dismiss'] : ['btn-command-palette'],
      },
      {
        id: 'export.chooseCommand',
        label: 'tutorial.row.chooseCommand',
        labelParams: { value: 'sig.pdf', command: 'palette.cmd.downloadSheets.label' },
        recheck: true,
        done: sheetsRequested,
        ring: () => ['palette-item-download-sheets', 'command-palette-input'],
      },
      {
        id: 'export.downloadAnyway',
        label: 'tutorial.row.downloadAnyway',
        labelParams: { command: 'preflight.downloadAnyway' },
        done: (s, { starter }) => s.exportedImposedPdfCount > starter.exportedImposedPdfCount,
        ring: () => ['preflight-download-anyway'],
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
