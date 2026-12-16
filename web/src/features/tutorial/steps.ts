import { isCompileCurrent, isImposedViewCurrent, selectCurrentSheets } from '@/state/store/helpers';
import { encodeOutputSide, spreadStart } from '@/features/canvas/spreadMath';
import type { MessageKey } from '@/i18n';
import type { RibbonTabId, StudioStore } from '@/state/studioStore';
import type { SampleManifest } from './manifest';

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

export type StepId = 'spreads' | 'edit' | 'typeset' | 'inspect' | 'impose' | 'export' | 'search';

/** Store fields the row checks and ring chains read. */
export type TutorialSlice = Pick<
  StudioStore,
  | 'structure'
  | 'activeSpreadPage'
  | 'previewSpreadPage'
  | 'canvasView'
  | 'activeChapter'
  | 'textDrafts'
  | 'smartTypographyCount'
  | 'rightToolPanel'
  | 'ribbonTab'
  | 'ribbonSheetOpen'
  | 'activeModal'
  | 'volumeSettings'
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
  | 'spotlight'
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
}

export interface TutorialRow {
  /** Stable id, `<step>.<row>`. */
  id: string;
  label: MessageKey;
  /** Placeholders filled from studio keys, so a renamed control renames the row. */
  labelParams?: Readonly<Record<string, MessageKey>>;
  /** Reads store state only, never click counts. */
  done: (s: TutorialSlice, ctx: CheckContext) => boolean;
  /** Events stay earned. A required result must still pass while the lesson is open. */
  recheck?: true | ((s: TutorialSlice, previous: TutorialSlice) => boolean);
  /**
   * `data-testid`s of the control the learner can touch now, best first. The ring takes the first
   * visible, enabled one; a control behind an open modal falls back to that modal's exit.
   */
  ring: (s: TutorialSlice, env: RingEnv) => readonly string[];
  /**
   * On a step's last row only: its `done` completes the step even when rows before it never
   * passed, because the learner reached the step's goal another way. Those rows stay unticked.
   */
  completesStep?: boolean;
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

/** The marked paragraph is saved without the marker, and no unsaved draft is left on it. */
export function markerRemoved(s: TutorialSlice, m: SampleManifest): boolean {
  const first = firstChapterId(s);
  const chapter = s.activeChapter;
  if (first === null || chapter?.node_id !== first) return false;
  const block = chapter.blocks.find((b) => b.index === m.targets.markerBlock);
  if (!block || block.text.includes(m.markerText)) return false;
  if (chapter.state_version !== undefined && chapter.state_version < (s.structure?.review_version ?? 0)) return false;
  return s.textDrafts[`${first}:${m.targets.markerBlock}`] === undefined;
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

/** Where search's Trim size command points (`CommandPalette`). */
export const TRIM_SPOTLIGHT = '[data-testid="select-trim-preset"]';

function shortTrailingCount(s: TutorialSlice): number | null {
  return s.diagnostics ? s.diagnostics.short_trailing_pages.length : null;
}

function overrideCount(s: TutorialSlice): number {
  return Object.keys(s.volumeSettings?.layout.chapter_overrides ?? {}).length;
}

/**
 * Steps 5 to 7 and the finish card need the full guide, which the Craft Inspector folds into a
 * card pinned above it.
 */
function closeInspector(get: () => StudioStore) {
  if (get().inspectorOpen) get().setInspectorOpen(false);
}

/** Compiles when the shown diagnostics are missing or stale; steps 4 to 6 read them. */
async function ensureCompiled(get: () => StudioStore) {
  const s = get();
  if (s.compileState !== 'ready' || s.diagnostics === null) {
    await s.compileActiveVolume({ preservePage: true });
  }
}

/** The inspector's ring chain: open it, expand Short Trailing Pages, then `testIds`. */
function trailingRing(s: TutorialSlice, testIds: readonly string[]): readonly string[] {
  if (!s.inspectorOpen) return ['status-inspector-toggle'];
  if (!s.diagnostics) return ['inspector-compile-btn'];
  if (!s.inspectorOpenSections.includes('trailing')) return ['inspector-tab-trailing'];
  return testIds;
}

/** The canvas shows, as a spread, a page listed short when the step began. */
function showsShortPage(s: TutorialSlice, starter: TutorialSlice): boolean {
  const total = s.diagnostics?.total_pages;
  if (s.canvasView !== 'spread' || total === undefined) return false;
  const shown = spreadStart(s.activeSpreadPage, total);
  return (starter.diagnostics?.short_trailing_pages ?? []).some((p) => spreadStart(p.page, total) === shown);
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
      {
        id: 'spreads.openText',
        label: 'tutorial.row.openText',
        done: (s) => s.canvasView === 'edit',
        ring: () => ['view-mode-edit'],
      },
      {
        id: 'spreads.backToSpread',
        label: 'tutorial.row.backToSpread',
        done: (s) => s.canvasView === 'spread',
        ring: () => ['view-mode-spread'],
      },
    ],
  },
  {
    id: 'edit',
    title: 'tutorial.step.edit.title',
    body: 'tutorial.step.edit.body',
    teaches: ['paragraph_edit', 'ribbon_tab', 'smart_typography'],
    requires: ['text_view'],
    // Opens Chapter I in the current view: the spread moves to its first page and its text loads,
    // so Text view opens on the marked paragraph.
    starter: async (get) => {
      const first = firstChapterId(get());
      if (first !== null) await get().selectNode(first, false);
    },
    rows: [
      {
        id: 'edit.fixParagraph',
        label: 'tutorial.row.fixParagraph',
        done: (s, { manifest }) => markerRemoved(s, manifest),
        // Reading another chapter does not undo the saved fix. A text revision needs fresh proof.
        recheck: (s, previous) =>
          s.activeChapter?.node_id === firstChapterId(s) ||
          s.structure?.review_version !== previous.structure?.review_version,
        ring: (s) => {
          if (s.canvasView !== 'edit') return ['view-mode-edit'];
          const first = firstChapterId(s);
          if (first === null) return [];
          if (s.activeChapter && s.activeChapter.node_id !== first) {
            return [`tree-node-${first}`, 'left-tab-literary', 'toggle-left-pane'];
          }
          return [`save-block-${first}-0`, `block-card-${first}-0`];
        },
      },
      {
        id: 'edit.applySmart',
        label: 'edit.applySmart',
        done: (s, { starter }) => s.smartTypographyCount > starter.smartTypographyCount,
        ring: (s, env) =>
          s.rightToolPanel === 'smart' && s.canvasView === 'edit'
            ? ['btn-smart-apply']
            : ribbonCommand(s, env, 'edit', 'ribbon-smart-typography'),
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
    teaches: ['craft_inspector', 'short_trailing_page', 'tighten_spacing'],
    requires: ['compile'],
    starter: async (get) => {
      // Without this the first open expands every section with findings, Short Trailing Pages
      // included, and row 2 would tick with no action.
      if (get().inspectorOpen) get().setInspectorOpen(false);
      get().setInspectorSections([]);
      // The canvas starts away from the short pages, so seeing one is the learner's own click.
      if (get().canvasView !== 'spread') get().switchCanvasView('spread');
      get().setActiveSpreadPage(1);
      await ensureCompiled(get);
    },
    // See the problem page, see what would change, then change it: the book never changes out
    // of sight.
    rows: [
      {
        id: 'inspect.openInspector',
        label: 'tutorial.row.openInspector',
        done: (s) => s.inspectorOpen,
        ring: () => ['status-inspector-toggle'],
      },
      {
        id: 'inspect.expandTrailing',
        label: 'tutorial.row.expandTrailing',
        labelParams: { section: 'inspector.tab.trailing' },
        done: (s) => s.inspectorOpenSections.includes('trailing'),
        ring: (s) => trailingRing(s, ['inspector-tab-trailing']),
      },
      {
        id: 'inspect.showShortPage',
        label: 'tutorial.row.showShortPage',
        done: (s, { starter }) => showsShortPage(s, starter),
        ring: (s) => {
          const first = s.diagnostics?.short_trailing_pages[0];
          return trailingRing(s, first ? [`trailing-page-${first.node_id}`] : []);
        },
      },
      {
        id: 'inspect.previewTighten',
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
        ring: (s) => trailingRing(s, ['inspector-nudge-preview']),
      },
      {
        id: 'inspect.tightenSpacing',
        recheck: true,
        label: 'inspector.nudgeApply',
        done: (s, { starter }) => {
          const now = shortTrailingCount(s);
          const before = shortTrailingCount(starter);
          return (
            isCompileCurrent(s) &&
            now !== null &&
            before !== null &&
            now < before &&
            overrideCount(s) > overrideCount(starter)
          );
        },
        ring: (s) => trailingRing(s, ['inspector-nudge-apply-previewed']),
        // Tighten spacing is enabled before any preview, and once it ran no short page is left
        // to see or preview: the rows before it can no longer pass.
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
    body: 'tutorial.step.export.body',
    teaches: ['export_notes'],
    requires: ['imposition', 'craft_inspector'],
    starter: async (get, m, isCurrent) => {
      closeInspector(get);
      await ensureCompiled(get);
      if (!isCurrent()) return;
      const imposed = selectCurrentSheets(get()) ?? (await get().imposeActiveVolume());
      if (!isCurrent()) return;
      const plan = imposed?.plan;
      const spec = imposed?.imposition;
      if (!plan || !spec) return;
      if (get().canvasView !== 'imposed') get().switchCanvasView('imposed');
      // View only: the sewing marks print on the back of signature 1's centre sheet.
      get().setActiveSheetIndex(
        encodeOutputSide(
          m.expected.centerfoldSheet,
          'back',
          plan.total_sheets,
          spec.duplex_mode,
          spec.reverse_manual_backs,
        ),
      );
    },
    rows: [
      {
        id: 'export.download',
        label: 'impose.downloadImposed',
        done: (s, { starter }) =>
          s.exportPreflight?.kind === 'imposed' ||
          s.exportedImposedPdfCount > starter.exportedImposedPdfCount,
        ring: (s, env) => ribbonCommand(s, env, 'impose', 'ribbon-impose-download'),
      },
      {
        id: 'export.downloadAnyway',
        label: 'preflight.downloadAnyway',
        done: (s, { starter }) => s.exportedImposedPdfCount > starter.exportedImposedPdfCount,
        ring: (s, env) =>
          s.exportPreflight?.kind === 'imposed'
            ? ['preflight-download-anyway']
            : ribbonCommand(s, env, 'impose', 'ribbon-impose-download'),
      },
    ],
  },
  {
    // Last, so the finish celebrates in the studio, after the learner came back from the
    // browser's download and closed search: nothing covers it.
    id: 'search',
    title: 'tutorial.step.search.title',
    body: 'tutorial.step.search.body',
    bodyTouch: 'tutorial.step.search.bodyTouch',
    teaches: ['search'],
    requires: ['ribbon_tab'],
    starter: async (get) => {
      closeInspector(get);
    },
    rows: [
      {
        id: 'search.open',
        label: 'tutorial.row.openSearch',
        done: (s) => s.activeModal?.kind === 'commandPalette',
        ring: () => ['btn-command-palette'],
      },
      {
        id: 'search.chooseTrim',
        label: 'tutorial.row.chooseCommand',
        labelParams: { command: 'palette.cmd.trim.label' },
        // Choosing Trim size in search closes it and points at the trim preset, which leaves the
        // pointer in `spotlight` for a few seconds: search is closed and its answer is on screen.
        done: (s) => s.activeModal === null && s.spotlight?.selector === TRIM_SPOTLIGHT,
        ring: (s) =>
          s.activeModal?.kind === 'commandPalette'
            ? ['palette-item-trim', 'command-palette-input']
            : ['btn-command-palette'],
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
  let from = progress.latched;
  for (let i = 0; i < from; i += 1) {
    const row = step.rows[i];
    if ((row.recheck === true || row.recheck?.(s, previous)) && !row.done(s, ctx)) {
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
 * does not stops the walk, unless the last row is `completesStep` and passes, which completes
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
  return last?.completesStep === true && last.done(s, ctx);
}
