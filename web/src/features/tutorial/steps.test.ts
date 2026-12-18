import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CoreCommand, SmartRule } from '@/client/generated/core';
import type {
  BookDiagnostics,
  ChapterView,
  ImposedOutput,
  NudgeReport,
  SignaturePlan,
  StructureReport,
  TypographyCleanReport,
  TypographyPreviewReport,
  VolumeSettingsView,
} from '@/client/types';
import {
  activeImageWarnings,
  collectCountedEngineWarnings,
} from '@/features/panels/inspectorWarnings';
import { defaultTranslator } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import type { InspectorNudgeState, TextDraft } from '@/state/store/types';
import { selectTextDraftCount, STUDIO_READ_CHAPTER_OPTS, TUTORIAL_BOOK_URL } from '@/state/store/helpers';
import { createMockClient } from '@/state/store/testHarness';
import { WasmQuireSession, initSync } from '@/wasm-pkg/quire_wasm.js';
import { quoteExample, hasTypographicQuotes } from './editEvidence';
import { lessonResult } from './lessonResults';
import { SAMPLE_MANIFEST as M } from './manifest';
import {
  breakExamples,
  changedEndings,
  checkRows,
  curledPassage,
  firstChapterId,
  latchRows,
  rowsSkipped,
  sewingExample,
  markerRemoved,
  paragraphPhase,
  STEPS,
  type CheckContext,
  type RingEnv,
  type RowProgress,
  type StepId,
  type TutorialSlice,
  type TutorialRow,
  type TutorialStep,
} from './steps';

// The real engine on the bundled tutorial book, set up the way the browser worker sets it up, so
// every number here is the number the Studio shows.

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const COMPILE_TIMEOUT_MS = 120_000;

/** The default fonts `quire.worker.ts` hands the core at init, read from its own list. */
function workerDefaultFonts(): Uint8Array[] {
  const src = readFileSync(path.join(WEB_ROOT, 'src/client/quire.worker.ts'), 'utf8');
  const list = /const DEFAULT_BROWSER_FONTS = \[([^\]]*)\]/.exec(src)?.[1] ?? '';
  const urls = [...list.matchAll(/'([^']+)'/g)].map((m) => m[1]);
  expect(urls.length).toBeGreaterThan(0);
  return urls.map((url) => readFileSync(path.join(WEB_ROOT, 'public', url)));
}

let wasmReady = false;

/** One engine session on the tutorial sample, driven by the commands the Studio client sends. */
class SampleBook {
  readonly session: WasmQuireSession;
  readonly volumeId: number;

  /** The bundled sample, or a book saved from it. */
  constructor(archive?: Uint8Array) {
    if (!wasmReady) {
      initSync({ module: readFileSync(path.join(WEB_ROOT, 'src/wasm-pkg/quire_wasm_bg.wasm')) });
      wasmReady = true;
    }
    this.session = new WasmQuireSession();
    for (const font of workerDefaultFonts()) this.session.add_font_bytes(font);
    let report = JSON.parse(archive
      ? this.session.load_project_archive(archive)
      : this.session.import_source_named(
        path.basename(TUTORIAL_BOOK_URL), readFileSync(path.join(WEB_ROOT, 'public', TUTORIAL_BOOK_URL)),
      )) as StructureReport;
    this.volumeId = report.volumes[0].volume_id;
    if (!archive) {
      // As the Studio opens the sample: guard off, then reopened from its archive with no history.
      this.setWidowControl(false);
      report = JSON.parse(this.session.load_project_archive(this.session.export_project_archive()));
      this.volumeId = report.volumes[0].volume_id;
    }
  }

  setWidowControl(enabled: boolean): VolumeSettingsView {
    return this.run({
      set_typography: { volume_id: this.volumeId, patch: { widow_orphan_control: enabled }, dry_run: false },
    });
  }

  run<T>(cmd: CoreCommand): T {
    return JSON.parse(this.session.execute_command(JSON.stringify(cmd))) as T;
  }

  structure(): StructureReport {
    return this.run({ inspect_structure: { tree_offset: 0, tree_limit: 200 } });
  }

  settings(): VolumeSettingsView {
    return this.run({ get_volume_settings: { volume_id: this.volumeId } });
  }

  compile(): BookDiagnostics {
    return this.run({ compile_book: { volume_id: this.volumeId } });
  }

  chapter(nodeId: number): ChapterView {
    return this.run({
      read_chapter: {
        node_id: nodeId,
        offset: 0,
        limit: 80,
        format: STUDIO_READ_CHAPTER_OPTS.format,
        include_inlines: STUDIO_READ_CHAPTER_OPTS.includeInlines,
      },
    });
  }

  private pageNumbersCommand(dryRun: boolean): CoreCommand {
    return {
      set_typography: {
        volume_id: this.volumeId,
        patch: { page_number_position: M.expected.pageNumberPosition },
        dry_run: dryRun,
      },
    };
  }

  previewPageNumbers(): TypographyPreviewReport {
    return this.run(this.pageNumbersCommand(true));
  }

  setPageNumbers(): VolumeSettingsView {
    return this.run(this.pageNumbersCommand(false));
  }

  nudge(dryRun: boolean): NudgeReport {
    const { nudge } = this.structure().bounds;
    return this.run({
      nudge_trailing_pages: {
        volume_id: this.volumeId,
        max_leading_delta_pt: nudge.max_leading_delta_pt.default,
        max_tracking_em: nudge.max_tracking_em.default,
        dry_run: dryRun,
      },
    });
  }

  /** The worker's `imposePdf` result for the whole book. */
  impose(): ImposedOutput {
    const meta = this.run<{
      output_pdf_pages: number;
      scale_factor: number;
      warnings?: string[];
      structured_warnings?: ImposedOutput['structured_warnings'];
      plan: SignaturePlan;
    }>({ impose_pdf: { volume_id: this.volumeId, all_signatures_zip: false } });
    return {
      pdfBytes: this.session.last_imposed_pdf(),
      outputPdfPages: meta.output_pdf_pages,
      scaleFactor: meta.scale_factor,
      warnings: meta.warnings ?? [],
      structured_warnings: meta.structured_warnings,
      plan: meta.plan,
    };
  }

  free() {
    this.session.free();
  }
}

/** The store as a fresh Studio holds it, so fields the walk never sets keep their real defaults. */
function freshStudioSlice(): TutorialSlice {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const state = handle.store.getState();
  handle.dispose();
  return state;
}

/**
 * Store-shaped state fed by the real engine. Each method does what the matching store action does
 * to the fields the row checks read.
 */
class Walk {
  s: TutorialSlice;

  constructor(readonly book: SampleBook) {
    this.s = freshStudioSlice();
    this.set({ structure: book.structure(), volumeSettings: book.settings() });
  }

  ctx(starter: TutorialSlice): CheckContext {
    return { starter, manifest: M };
  }

  set(p: Partial<TutorialSlice>) {
    this.s = { ...this.s, ...p };
  }

  /** A text or layout write drops the compiled and imposed output (`invalidateCompiled`). */
  private dropCompiled() {
    this.set({ compileState: 'idle', diagnostics: null, imposedOutput: null });
  }

  private firstChapter(): number {
    const first = firstChapterId(this.s);
    if (first === null) throw new Error('the sample has no chapter');
    return first;
  }

  private markerKey() {
    return `${this.firstChapter()}:${M.targets.markerBlock}`;
  }

  view(canvasView: TutorialSlice['canvasView']) {
    this.set({ canvasView });
  }

  /** An uncompiled book turns pages in Quick Preview; a compiled one in its spreads. */
  turnPage() {
    if (this.s.diagnostics === null) this.set({ previewSpreadPage: this.s.previewSpreadPage + 1 });
    else this.set({ activeSpreadPage: this.s.activeSpreadPage + 1 });
  }

  openFirstChapter() {
    this.set({ activeChapter: this.book.chapter(this.firstChapter()) });
  }

  markerBlock() {
    const block = this.s.activeChapter?.blocks.find((b) => b.index === M.targets.markerBlock);
    if (!block) throw new Error('the marked paragraph is not loaded');
    return block;
  }

  /** The learner deletes the marker in the paragraph's editor, not saved yet. */
  draftMarkerFix() {
    const block = this.markerBlock();
    const value = (block.markup ?? block.text).replace(`${M.markerText} `, '');
    expect(value).not.toContain(M.markerText);
    this.set({
      textDrafts: { ...this.s.textDrafts, [this.markerKey()]: { value, format: 'markup' } },
    });
  }

  /** Save: `edit_block` with the draft, then the store drops the draft and rereads the book and the chapter. */
  saveMarkerFix() {
    const { [this.markerKey()]: draft, ...rest } = this.s.textDrafts;
    if (!draft) throw new Error('nothing typed to save');
    this.book.run({
      edit_text: {
        edit_block: {
          node_id: this.firstChapter(),
          block_index: M.targets.markerBlock,
          new_text: draft.value,
          format: draft.format,
        },
      },
    });
    this.set({ textDrafts: rest, structure: this.book.structure(), activeChapter: this.book.chapter(this.firstChapter()) });
    this.dropCompiled();
  }

  /** The learner types words before the quotation that opens the next paragraph, and saves. */
  addWordsBeforeQuote() {
    const index = M.targets.markerBlock + 1;
    const block = this.s.activeChapter?.blocks.find((b) => b.index === index);
    if (!block) throw new Error('the quoted paragraph is not loaded');
    this.book.run({
      edit_text: {
        edit_block: { node_id: this.firstChapter(), block_index: index, new_text: `Then, ${block.markup ?? block.text}`, format: 'markup' },
      },
    });
    this.set({ structure: this.book.structure(), activeChapter: this.book.chapter(this.firstChapter()) });
    this.dropCompiled();
  }

  /** Edit Review's Apply: a dry-run scan, then the real pass at that state version. */
  applySmartTypography(rules?: SmartRule[]): TypographyCleanReport {
    const scan = this.book.run<TypographyCleanReport & { state_version: number }>({
      edit_text: { smart_typography: { options: { rules, samples: { limit: 0 } }, dry_run: true } },
    });
    const report = this.book.run<TypographyCleanReport>({
      edit_text: {
        smart_typography: {
          options: { rules },
          dry_run: false,
          expected_state_version: scan.state_version,
        },
      },
    });
    if (report.blocks_modified > 0 || report.titles_modified > 0) {
      this.set({ smartTypographyCount: this.s.smartTypographyCount + 1 });
    }
    this.set({
      structure: this.book.structure(),
      activeChapter: this.book.chapter(this.firstChapter()),
    });
    this.dropCompiled();
    return report;
  }

  openModal(kind: 'bookOptions' | 'imposeOptions' | 'commandPalette') {
    this.set({ activeModal: { kind } });
  }

  closeModal() {
    this.set({ activeModal: null });
  }

  /** Undo: the store rereads the book and the open chapter, and drops the compiled output. */
  undo() {
    this.book.run('undo');
    const chapter = this.s.activeChapter;
    this.set({
      structure: this.book.structure(),
      volumeSettings: this.book.settings(),
      activeChapter: chapter && this.book.chapter(chapter.node_id),
    });
    this.dropCompiled();
  }

  /** Book Options writes the layout without a recompile, so the compile is dropped. */
  setPageNumbers(): VolumeSettingsView {
    const settings = this.book.setPageNumbers();
    this.set({ volumeSettings: settings });
    this.dropCompiled();
    return settings;
  }

  compile(): BookDiagnostics {
    const diagnostics = this.book.compile();
    this.set({ diagnostics, compileState: 'ready' });
    return diagnostics;
  }

  /** Recompiles only when the shown diagnostics are missing or stale, as the starters do. */
  ensureCompiled() {
    if (this.s.compileState !== 'ready' || this.s.diagnostics === null) this.compile();
  }

  setWidowControl(enabled: boolean) {
    this.set({ volumeSettings: this.book.setWidowControl(enabled) });
    this.dropCompiled();
  }

  /** Opening after `setInspectorSections` keeps the sections as they are (test below). */
  openInspector() {
    this.set({ inspectorOpen: true });
  }

  expandWidows() {
    this.set({ inspectorOpenSections: [...this.s.inspectorOpenSections, 'widows'] });
  }

  showBreak(index = 0) {
    const page = this.s.diagnostics!.widows_and_orphans[index].page;
    this.set({ canvasView: 'spread', activeSpreadPage: page });
  }

  expandTrailing() {
    this.set({ inspectorOpenSections: [...this.s.inspectorOpenSections, 'trailing'] });
  }

  /** The listed short page's link: the canvas shows that page's spread. */
  showShortPage(index = 0) {
    const page = this.s.diagnostics!.short_trailing_pages[index].page;
    this.set({ canvasView: 'spread', activeSpreadPage: page });
  }

  /** Preview: a dry run whose report the inspector keeps. */
  previewTighten(): NudgeReport {
    const report = this.book.nudge(true);
    this.set({ inspectorNudgeState: { report, meta: {} as InspectorNudgeState['meta'] } });
    return report;
  }

  /** Tighten spacing: the real run, then the store recompiles and rereads the settings. */
  tightenSpacing(): NudgeReport {
    const report = this.book.nudge(false);
    this.set({
      diagnostics: this.book.compile(),
      compileState: 'ready',
      imposedOutput: null,
      volumeSettings: this.book.settings(),
    });
    return report;
  }

  /** Impose Options writes the imposition; sheets already imposed stay until the next impose. */
  setSewingMarks(): VolumeSettingsView {
    const settings = this.book.run<VolumeSettingsView>({
      set_imposition: {
        volume_id: this.book.volumeId,
        patch: { sewing_marks: { mode: M.expected.sewingMode } },
        reset_page_paper: false,
      },
    });
    this.set({ volumeSettings: settings, reimposeOwed: this.s.imposedOutput !== null });
    return settings;
  }

  /** Impose Sheets: compile if stale, impose, show the Sheets view. */
  impose(): ImposedOutput {
    this.ensureCompiled();
    const imposed = this.book.impose();
    const { imposition, imposition_summary } = this.s.volumeSettings!;
    this.set({
      imposedOutput: { ...imposed, imposition, imposition_summary },
      reimposeOwed: false,
      compileState: 'ready', canvasView: 'imposed',
    });
    return imposed;
  }

  /** What `exportPreflightDue('imposed')` reads, from the same helpers. */
  exportNotes() {
    const s = this.s;
    const volume = s.structure?.volumes.find((v) => v.volume_id === this.book.volumeId);
    return {
      textDrafts: selectTextDraftCount(s),
      shortTrailing: s.diagnostics?.short_trailing_pages.length ?? 0,
      widows: s.diagnostics?.widows_and_orphans.length ?? 0,
      images: activeImageWarnings(
        s.diagnostics,
        [],
        s.volumeSettings?.artwork_diagnostics,
        false,
        volume?.node_ids?.length ? new Set(volume.node_ids) : null,
      ),
      engine: collectCountedEngineWarnings(
        {
          diagnostics: s.diagnostics,
          volumeSettings: s.volumeSettings,
          imposedOutput: s.imposedOutput,
        },
        defaultTranslator,
      ),
    };
  }

  /** Print Sheets PDF: the check opens every time, notes or not. */
  requestImposedExport() {
    this.impose();
    this.set({ exportPreflight: { kind: 'imposed' } });
  }

  confirmExportPreflight() {
    this.set({ exportPreflight: null });
    this.downloaded();
  }

  private downloaded() {
    this.set({ exportedImposedPdfCount: this.s.exportedImposedPdfCount + 1 });
  }
}

const step = (id: StepId): TutorialStep => {
  const found = STEPS.find((st) => st.id === id);
  if (!found) throw new Error(`no step ${id}`);
  return found;
};

const row = (id: string) => {
  const found = STEPS.flatMap((st) => st.rows).find((r) => r.id === id);
  if (!found) throw new Error(`no row ${id}`);
  return found;
};

/** The controls a row's cues point at, in the order the ring looks for them. */
const targets = (r: TutorialRow, s: TutorialSlice, env: RingEnv = { phone: false }) => r.cues(s, env).map((c) => c.target);
/** The sentences a row's cues say. */
const says = (r: TutorialRow, s: TutorialSlice, env: RingEnv = { phone: false }) => r.cues(s, env).map((c) => c.say.key);

/** Each step's starter, applied to the walk as `STEPS[i].starter` applies it to the store. */
const STARTERS: Record<StepId, (w: Walk) => void> = {
  spreads: (w) => w.set({ canvasView: 'spread', activeSpreadPage: 1 }),
  edit: (w) => w.openFirstChapter(),
  quotes: (w) => w.openFirstChapter(),
  typeset: () => {},
  inspect: (w) => {
    w.set({ inspectorOpen: false, inspectorOpenSections: [], canvasView: 'spread', activeSpreadPage: 1 });
    w.ensureCompiled();
  },
  endings: (w) => {
    w.view('spread');
    w.ensureCompiled();
  },
  impose: (w) => {
    w.set({ inspectorOpen: false });
    if (w.s.canvasView === 'imposed') w.view('spread');
    w.ensureCompiled();
  },
  export: (w) => {
    w.ensureCompiled();
    if (w.s.imposedOutput === null) w.impose();
    w.view('imposed');
  },
};

/** The learner's actions per step, in order. */
interface LearnerAction {
  does: string;
  run: (w: Walk) => unknown;
  /** Rows latched once the action is done. */
  latched: number;
}

const ACTIONS: Record<StepId, readonly LearnerAction[]> = {
  spreads: [
    { does: 'turn a page', run: (w) => w.turnPage(), latched: 1 },
  ],
  edit: [
    { does: 'open Text view', run: (w) => w.view('edit'), latched: 0 },
    { does: 'type the fix without saving', run: (w) => w.draftMarkerFix(), latched: 0 },
    { does: 'save the paragraph', run: (w) => w.saveMarkerFix(), latched: 1 },
  ],
  quotes: [
    { does: 'apply Smart Typography', run: (w) => w.applySmartTypography(), latched: 1 },
    { does: 'proof the quotes in Spread', run: (w) => w.view('spread'), latched: 2 },
  ],
  typeset: [
    { does: 'open Book Options', run: (w) => w.openModal('bookOptions'), latched: 1 },
    { does: 'set page numbers', run: (w) => w.setPageNumbers(), latched: 2 },
    { does: 'close Book Options', run: (w) => w.closeModal(), latched: 2 },
    { does: 'compile the book', run: (w) => w.compile(), latched: 3 },
  ],
  inspect: [
    { does: 'open the Craft Inspector', run: (w) => w.openInspector(), latched: 1 },
    { does: 'expand Widows & Orphans', run: (w) => w.expandWidows(), latched: 2 },
    { does: 'open a spread with an isolated line', run: (w) => w.showBreak(), latched: 3 },
    { does: 'turn the widow guard on', run: (w) => w.setWidowControl(true), latched: 4 },
    { does: 'check the new page breaks', run: (w) => w.compile(), latched: 5 },
  ],
  endings: [
    { does: 'expand Short Trailing Pages', run: (w) => w.expandTrailing(), latched: 1 },
    { does: 'click a short page', run: (w) => w.showShortPage(), latched: 2 },
    { does: 'preview the tightening', run: (w) => w.previewTighten(), latched: 3 },
    { does: 'tighten spacing', run: (w) => w.tightenSpacing(), latched: 4 },
  ],
  impose: [
    { does: 'open Impose Options', run: (w) => w.openModal('imposeOptions'), latched: 1 },
    { does: 'set sewing marks', run: (w) => w.setSewingMarks(), latched: 2 },
    { does: 'close Impose Options', run: (w) => w.closeModal(), latched: 2 },
    { does: 'impose the sheets', run: (w) => w.impose(), latched: 3 },
  ],
  export: [
    { does: 'open search', run: (w) => w.openModal('commandPalette'), latched: 1 },
    { does: 'choose Print Sheets PDF', run: (w) => { w.closeModal(); w.requestImposedExport(); }, latched: 2 },
    { does: 'choose Download', run: (w) => w.confirmExportPreflight(), latched: 3 },
  ],
};

/** Puts the walk where step `id` begins and returns that starter slice. */
function begin(w: Walk, id: StepId): TutorialSlice {
  STARTERS[id](w);
  return w.s;
}

it('keeps the spread through a compile only while page breaks are compared, unless the caller says otherwise', async () => {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const state = () => handle.store.getState();
  try {
    await state().connectClient();
    await state().importManuscript(
      new File([new Uint8Array([0x50, 0x4b, 0x03, 0x04])], 'book.epub', { type: 'application/epub+zip' }),
    );
    const pageAfterCompile = async (opts?: { preservePage?: boolean }) => {
      state().setActiveSpreadPage(4);
      expect(await state().compileActiveVolume(opts)).not.toBeNull();
      return state().activeSpreadPage;
    };
    // No tutorial, every lesson, then the finish card past the last one.
    for (const index of [null, ...STEPS.keys(), STEPS.length]) {
      const id = index === null ? 'no tutorial' : STEPS[index]?.id ?? 'finish card';
      state().setTutorialStep(index);
      expect(await pageAfterCompile(), id).toBe(id === 'inspect' ? 4 : 1);
      expect(await pageAfterCompile({}), id).toBe(id === 'inspect' ? 4 : 1);
      expect(await pageAfterCompile({ preservePage: true }), id).toBe(4);
      expect(await pageAfterCompile({ preservePage: false }), id).toBe(1);
    }
  } finally {
    handle.dispose();
  }
});

describe('tutorial steps on the real engine and the bundled sample', () => {
  let book: SampleBook;
  let w: Walk;

  beforeEach(() => {
    book = new SampleBook();
    w = new Walk(book);
    return () => book.free();
  }, COMPILE_TIMEOUT_MS);

  it(
    'states manifest numbers that match the engine after import and a compile at defaults',
    () => {
      const defaults = w.compile();
      const settings = w.s.volumeSettings!;
      expect(settings.layout.page_number_position).toBe('bottom_center');
      expect(settings.layout.page_number_position).not.toBe(M.expected.pageNumberPosition);
      expect(settings.imposition.sewing_marks.mode).toBe('none');
      expect(settings.imposition.sewing_marks.mode).not.toBe(M.expected.sewingMode);
      expect(settings.imposition.sheets_per_signature).toBe(4);
      // Only the tutorial opens the sample with the guard off; the core default stays on.
      expect(settings.layout.widow_orphan_control).toBe(false);
      expect(defaults.widows_and_orphans.length).toBeGreaterThan(0);

      expect(defaults.total_pages).toBe(M.expected.totalPages);
      expect(defaults.short_trailing_pages).toHaveLength(M.expected.shortTrailing);
      expect(defaults.image_warnings).toHaveLength(M.expected.imageWarnings);
      expect(defaults.signature_plan.total_sheets).toBe(M.expected.totalSheets);
      expect(defaults.signature_plan.blank_pages).toBe(M.expected.blankPages);
      // Signature 1 is the first `sheets_per_signature` sheets; its centre fold is the last one.
      expect(defaults.signature_plan.sheets_per_sig[0]).toBe(M.expected.centerfoldSheet);
      // The guard moves lines between pages but adds no page, sheet or short ending.
      w.setWidowControl(true);
      const guarded = w.compile();
      expect(guarded.widows_and_orphans).toHaveLength(0);
      expect(guarded.total_pages).toBe(defaults.total_pages);
      expect(guarded.signature_plan.total_sheets).toBe(defaults.signature_plan.total_sheets);
      expect(guarded.short_trailing_pages).toHaveLength(M.expected.shortTrailing);
      w.setWidowControl(false);

      const first = book.chapter(firstChapterId(w.s)!);
      const marked = first.blocks.find((b) => b.index === M.targets.markerBlock);
      expect(marked?.text).toBe(M.markerParagraph);
      expect(marked?.markup).toBe(M.markerParagraph);
      expect(M.markerParagraph.split(`${M.markerText} `)).toHaveLength(2);
      const titles = w.s.structure!.tree.map((n) => n.title);
      expect(titles.filter((t) => t.includes('(draft)'))).toEqual([]);
    },
    COMPILE_TIMEOUT_MS,
  );

  it('keeps the whole sample paragraph intact through an edit, a save and Smart Typography', () => {
    w.openFirstChapter();
    w.view('edit');
    const key = `${firstChapterId(w.s)}:${M.targets.markerBlock}`;
    const target = () => targets(row('edit.fixParagraph'), w.s);
    const edit = (value: string) => w.set({ textDrafts: { [key]: { value, format: 'plain' } } });
    expect(paragraphPhase(w.s, M)).toBe('remove');
    const corrected = M.markerParagraph.replace(M.markerText, '');
    for (const value of [corrected.slice(1), corrected.slice(0, -1), corrected.slice(corrected.indexOf('Indeed'))]) {
      edit(value);
      expect(target()).toEqual(['tutorial-restore-paragraph']);
      w.saveMarkerFix();
      expect(markerRemoved(w.s, M)).toBe(false);
      expect(target()).toEqual(['tutorial-restore-paragraph']);
    }
    edit(corrected);
    expect(paragraphPhase(w.s, M)).toBe('save');
    expect(target()).toEqual([`save-block-${key.replace(':', '-')}`]);
    w.saveMarkerFix();
    expect(markerRemoved(w.s, M)).toBe(true);
    const writing = { ...w.s, savingText: { [key]: { value: corrected, format: 'plain' as const } } };
    expect(markerRemoved(writing, M)).toBe(false);
    w.applySmartTypography();
    expect(w.markerBlock().text).toBe(M.markerParagraph.replace(`${M.markerText} `, ''));
    expect(markerRemoved(w.s, M)).toBe(true);
  }, COMPILE_TIMEOUT_MS);

  it('restores only the marked paragraph, whatever else was deleted or split around it', () => {
    w.openFirstChapter();
    w.view('edit');
    const first = firstChapterId(w.s)!;
    const key = `${first}:${M.targets.markerBlock}`;
    const original = w.s.activeChapter!;
    const structure = (undo_depth: number) => ({
      ...w.s.structure!, undo_depth, undo_scope: undo_depth ? { affects_text: true, node_ids: [first] } : null,
    });
    const reindex = (texts: string[]): ChapterView => ({
      ...original,
      total_blocks: texts.length,
      blocks: texts.map((text, index) => ({ ...original.blocks[1], index, text })),
    });
    const texts = original.blocks.map((b) => b.text);
    const others = texts.slice(1);
    const corrected = M.markerParagraph.replace(`${M.markerText} `, '');
    const damaged = corrected.slice(corrected.indexOf('Indeed'));
    const cut = corrected.indexOf('Indeed');
    const look = (blocks: string[], draft?: TextDraft, undo = 1) => {
      const s: TutorialSlice = {
        ...w.s, activeChapter: reindex(blocks), structure: structure(undo), textDrafts: draft ? { [key]: draft } : {},
      };
      return [paragraphPhase(s, M), targets(row('edit.fixParagraph'), s)];
    };
    const restore = ['wrong', ['tutorial-restore-paragraph']];
    const undo = ['undo', ['btn-undo']];
    const skip = ['lost', ['skip']];

    // One fewer, the same and one more: deleting and splitting paragraphs after the marked one.
    const half = others[0].length / 2;
    const around = [
      others.slice(1),
      others,
      [others[0].slice(0, half), others[0].slice(half), ...others.slice(1)],
    ];
    for (const rest of around) {
      const count = rest.length + 1;
      for (const target of [undefined, { count, kind: 'paragraph' }, { count: count + 1, kind: 'paragraph' }]) {
        const draft = { value: damaged, format: 'plain' as const, target };
        for (const saved of [M.markerParagraph, corrected]) {
          expect(look([saved, ...rest], draft), `${count} blocks`).toEqual(restore);
        }
      }
      expect(look([damaged, ...rest])).toEqual(restore);
      // A misplaced draft of some other paragraph is never dropped, and nothing here needs Undo.
      const foreign = { value: `${others[1]}!`, format: 'plain' as const, target: { count: count + 1, kind: 'paragraph' } };
      expect(look([M.markerParagraph, ...rest], foreign)).toEqual(skip);
      // The paragraph itself is gone or split in two. Restoring would overwrite or repeat text.
      for (const blocks of [rest, [corrected.slice(0, cut), corrected.slice(cut), ...rest]]) {
        for (const draft of [undefined, { value: corrected, format: 'plain' as const }]) {
          expect(look(blocks, draft)).toEqual(undo);
          expect(look(blocks, draft, 0)).toEqual(skip);
        }
      }
    }

    // The engine's own deletions agree: a neighbour first, then the marked paragraph.
    const remove = (index: number) => {
      const { total_blocks } = w.s.activeChapter!;
      w.book.run({ edit_text: { delete_blocks: { node_id: first, block_indices: [index] } } });
      w.set({ structure: w.book.structure() });
      w.openFirstChapter();
      expect(w.s.activeChapter!.total_blocks).toBe(total_blocks - 1);
    };
    remove(3);
    w.set({ textDrafts: { [key]: { value: damaged, format: 'plain' } } });
    expect(paragraphPhase(w.s, M)).toBe('wrong');
    w.set({ textDrafts: {} });
    expect(paragraphPhase(w.s, M)).toBe('remove');
    remove(M.targets.markerBlock);
    expect(paragraphPhase(w.s, M)).toBe('undo');
    for (const undo_scope of [
      null, { affects_text: false }, { affects_text: true }, { affects_text: true, node_ids: [first + 1] },
      { affects_text: true, node_ids: [first], blocks: [M.targets.markerBlock + 1] },
      { affects_text: true, node_ids: [first, first + 1] },
    ]) {
      const s = { ...w.s, structure: { ...w.s.structure!, undo_scope } };
      expect(paragraphPhase(s, M)).toBe('lost');
      expect(targets(row('edit.fixParagraph'), s)).toEqual(['skip']);
    }
    // In the same session and after reopening, Undo would now revert page numbers.
    const reopened = new SampleBook(w.book.session.export_project_archive());
    try {
      for (const saved of [w.book, reopened]) {
        saved.setPageNumbers();
        const s = { ...w.s, structure: saved.structure(), activeChapter: saved.chapter(first) };
        expect(s.structure.undo_depth).toBeGreaterThan(0);
        expect(s.structure.undo_scope?.affects_text).toBe(false);
        expect(paragraphPhase(s, M)).toBe('lost');
      }
    } finally {
      reopened.free();
    }
    w.set({ structure: structure(0) });
    expect(paragraphPhase(w.s, M)).toBe('lost');
  }, COMPILE_TIMEOUT_MS);

  it(
    'takes back a step\'s result once Undo takes back its work, on the same visit and on return, and its tasks finish it again',
    () => {
      const finished = (st: TutorialStep) => ({ latched: st.rows.length, skipped: [] });
      for (const st of STEPS) {
        const starter = begin(w, st.id);
        const start = book.structure().undo_depth;
        let progress: RowProgress = { latched: 0, skipped: [] };
        for (const action of ACTIONS[st.id]) {
          const previous = w.s;
          action.run(w);
          progress = checkRows(st, progress, w.s, w.ctx(starter), previous);
        }
        expect(progress, st.id).toEqual(finished(st));
        const changes = book.structure().undo_depth - start;
        expect(changes > 0, st.id).toBe(!!st.changesBook);
        if (!changes) continue;

        const done = w.s;
        for (let i = 0; i < changes; i += 1) w.undo();
        expect(checkRows(st, progress, w.s, w.ctx(starter), done).latched, `${st.id}, same visit`)
          .toBeLessThan(st.rows.length);
        // On return the finished mark no longer counts (stepCheckpoints.test.ts), so the rows are
        // walked from the start, and may not show the result either.
        const back = begin(w, st.id);
        progress = checkRows(st, { latched: 0, skipped: [] }, back, w.ctx(back));
        expect(progress.latched, `${st.id}, on return`).toBeLessThan(st.rows.length);
        for (const action of ACTIONS[st.id]) {
          const previous = w.s;
          action.run(w);
          progress = checkRows(st, progress, w.s, w.ctx(back), previous);
        }
        expect(progress, `${st.id}, done again`).toEqual(finished(st));
      }
    },
    COMPILE_TIMEOUT_MS,
  );

  it('sends the learner back to the first chapter from any other one, and to Text from any other view', () => {
    w.openFirstChapter();
    const fix = row('edit.fixParagraph');
    const first = firstChapterId(w.s)!;
    for (const id of [null, ...w.s.structure!.tree.map((n) => n.id)]) {
      const activeChapter = id === null ? null : book.chapter(id);
      for (const canvasView of ['spread', 'edit'] as const) {
        const s = { ...w.s, canvasView, activeChapter };
        const away = id !== first;
        expect(paragraphPhase(s, M) === 'chapter').toBe(away);
        const ring = targets(fix, s);
        if (canvasView === 'spread') expect(ring).toEqual(['view-mode-edit']);
        else if (away) expect(ring).toEqual([`tree-node-${first}`, 'left-tab-literary', 'toggle-left-pane']);
        else expect(ring).toEqual([`block-editor-${first}-${M.targets.markerBlock}`]);
      }
    }
  }, COMPILE_TIMEOUT_MS);

  it.each(['Back', 'reload'])('accepts the finished quotes lesson again after %s, and never a book with straight quotes', (how) => {
    const quotes = step('quotes');
    const arrive = (walk: Walk) => {
      begin(walk, 'quotes');
      walk.view('spread');
      return checkRows(quotes, { latched: 0, skipped: [] }, walk.s, walk.ctx(walk.s));
    };
    expect(arrive(w).latched).toBe(0);
    expect(hasTypographicQuotes(w.s.activeChapter)).toBe(false);
    w.view('edit');
    w.draftMarkerFix();
    w.saveMarkerFix();
    // The corrected paragraph alone still needs a pass.
    expect(quotes.rows[arrive(w).latched].id).toBe('quotes.applySmart');
    w.applySmartTypography();

    const reopened = how === 'reload' ? new SampleBook(w.book.session.export_project_archive()) : null;
    try {
      const again = reopened ? new Walk(reopened) : w;
      const count = again.s.smartTypographyCount;
      if (reopened) expect(count).toBe(0);
      const progress = arrive(again);
      // No row is left to ring, so nothing points at an Apply with no changes to make.
      expect(progress).toEqual({ latched: quotes.rows.length, skipped: [] });
      const report = again.applySmartTypography();
      expect(report.blocks_modified + report.titles_modified).toBe(0);
      expect(again.s.smartTypographyCount).toBe(count);
      // This visit changed no quotes, so the result shows no before and after.
      expect(lessonResult(quotes, progress)).toBe('tutorial.result.quotes');
      expect(quoteExample(again.s.activeChapter, again.s.activeChapter, true)).toBeUndefined();
    } finally {
      reopened?.free();
    }
  }, COMPILE_TIMEOUT_MS);

  it('finishes the quotes step after a pass that leaves the passage straight, until Undo takes the pass back', () => {
    const quotes = step('quotes');
    const smart = row('quotes.applySmart');
    const cases: [string, (w: Walk) => void][] = [
      ['the double quotes rule off', (w) => w.applySmartTypography(['ellipsis', 'dashes', 'single_quotes', 'primes', 'hebrew', 'spaces'])],
      ['words added before the quotation', (w) => w.applySmartTypography()],
    ];
    for (const [how, apply] of cases) {
      const walk = new Walk(new SampleBook());
      try {
        walk.openFirstChapter();
        if (how.startsWith('words')) walk.addWordsBeforeQuote();
        const starter = begin(walk, 'quotes');
        const ctx = walk.ctx(starter);
        expect(smart.done(walk.s, ctx), how).toBe(false);
        const before = walk.s;
        apply(walk);
        expect(walk.s.smartTypographyCount, how).toBe(starter.smartTypographyCount + 1);
        expect(curledPassage(walk.s), how).toBe(false);
        const progress = checkRows(quotes, { latched: 0, skipped: [] }, walk.s, ctx, before);
        // A return with the finished mark shows the result, though the new visit made no pass.
        expect(checkRows(quotes, { latched: quotes.rows.length, skipped: [] }, walk.s, walk.ctx(walk.s)).latched, `${how}, on return`)
          .toBe(quotes.rows.length);
        expect(progress.latched, how).toBeGreaterThan(0);
        const done = walk.s;
        walk.undo();
        expect(checkRows(quotes, progress, walk.s, ctx, done).latched, how).toBe(0);
      } finally {
        walk.book.free();
      }
    }
  }, COMPILE_TIMEOUT_MS);

  it(
    'passes Fix a paragraph only once the marker is saved away with no draft left on it, and Smart Typography only once a pass ran',
    () => {
      const starter = begin(w, 'edit');
      const ctx = w.ctx(starter);
      const fix = row('edit.fixParagraph');
      const smart = row('quotes.applySmart');

      expect(markerRemoved(w.s, M)).toBe(false);
      expect(fix.done(w.s, ctx)).toBe(false);
      expect(smart.done(w.s, ctx)).toBe(false);

      // Another chapter open: the check reads the first chapter only.
      const second = w.s.structure!.tree[1].id;
      expect(fix.done({ ...w.s, activeChapter: book.chapter(second) }, ctx)).toBe(false);

      w.view('edit');
      w.draftMarkerFix();
      expect(fix.done(w.s, ctx)).toBe(false);

      w.saveMarkerFix();
      expect(w.markerBlock().text).not.toContain(M.markerText);
      expect(fix.done(w.s, ctx)).toBe(true);
      const saved = w.s;
      const away = { ...saved, activeChapter: book.chapter(second) };
      const progress = checkRows(step('edit'), { latched: 0, skipped: [] }, saved, ctx);
      expect(progress.latched).toBe(1);
      for (const other of [away, { ...saved, activeChapter: null }]) {
        expect(checkRows(step('edit'), progress, other, ctx, saved)).toBe(progress);
      }
      // Reopening the saved paragraph with an unsaved draft unticks the check until it is saved.
      w.draftMarkerFix();
      expect(fix.done(w.s, ctx)).toBe(false);
      expect(checkRows(step('edit'), progress, w.s, ctx, saved).latched).toBe(0);
      w.saveMarkerFix();
      expect(fix.done(w.s, ctx)).toBe(true);

      const original = starter.activeChapter;
      const straight = quoteExample(original, w.s.activeChapter, false);
      expect(straight).toMatchObject({ open: '"', close: '"', words: 'We have not cared to live in the place ourselves,' });
      expect(quoteExample(original, w.s.activeChapter, true)).toBeUndefined();
      for (const [open, close] of [['„', '“'], ['„', '”'], ['«', '»'], ['“', '”'], ['"', '”'], ['“', '"']]) {
        const chapter = w.s.activeChapter!;
        const passage = {
          ...chapter,
          blocks: chapter.blocks.map((block) => block.index === M.targets.markerBlock + 1
            ? { ...block, text: block.text.replace('"', open).replace(/" /u, close + ' ') } : block),
        };
        const complete = open !== '"' && close !== '"';
        expect(hasTypographicQuotes(passage)).toBe(complete);
        expect(quoteExample(original, passage, true)).toEqual(complete ? { ...straight, open, close } : undefined);
      }
      const report = w.applySmartTypography();
      expect(quoteExample(original, w.s.activeChapter, true)).toEqual({ ...straight, open: '“', close: '”' });
      expect(quoteExample(original, w.s.activeChapter, false)).toBeUndefined();
      expect(quoteExample(original, away.activeChapter, true)).toBeUndefined();
      expect(report.blocks_modified).toBeGreaterThan(0);
      expect(w.s.smartTypographyCount).toBe(starter.smartTypographyCount + 1);
      expect(smart.done(w.s, ctx)).toBe(true);
      expect(fix.done(w.s, ctx)).toBe(true);
      // An old paragraph, or a different chapter after a text revision, cannot prove the fix.
      for (const stale of [away, saved]) {
        const changed = { ...stale, structure: w.s.structure };
        expect(checkRows(step('edit'), progress, changed, ctx, stale).latched).toBe(0);
      }
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'keeps 32 pages, 8 sheets and 2 short trailing pages when the typeset step sets page numbers, and counts only a compile of that layout',
    () => {
      // A compile before the change, which must not satisfy the compile row.
      w.compile();
      const starter = begin(w, 'typeset');
      const ctx = w.ctx(starter);
      const setNumbers = row('typeset.setPageNumbers');
      const compileRow = row('typeset.compile');
      expect(setNumbers.done(w.s, ctx)).toBe(false);

      const dry = book.previewPageNumbers();
      const { totalPages, totalSheets } = M.expected;
      expect([dry.before_pages, dry.after_pages]).toEqual([totalPages, totalPages]);
      expect([dry.before_sheets, dry.after_sheets]).toEqual([totalSheets, totalSheets]);
      expect(dry.after_blanks).toBe(M.expected.blankPages);
      expect(book.settings().layout.page_number_position).toBe('bottom_center');

      w.openModal('bookOptions');
      const settings = w.setPageNumbers();
      expect(settings.layout.page_number_position).toBe(M.expected.pageNumberPosition);
      expect(setNumbers.done(w.s, ctx)).toBe(true);
      w.closeModal();
      expect(w.s.diagnostics).toBeNull();
      expect(compileRow.done(w.s, ctx)).toBe(false);

      const diag = w.compile();
      expect(diag.total_pages).toBe(M.expected.totalPages);
      expect(diag.signature_plan.total_sheets).toBe(M.expected.totalSheets);
      expect(diag.short_trailing_pages).toHaveLength(M.expected.shortTrailing);
      // The guard stays off until the inspect step turns it on.
      expect(w.s.volumeSettings!.layout.widow_orphan_control).toBe(false);
      expect(diag.image_warnings).toHaveLength(M.expected.imageWarnings);
      expect(compileRow.done(w.s, ctx)).toBe(true);
      // Still open over the canvas, or still flushing a patch: not done yet.
      expect(compileRow.done({ ...w.s, activeModal: { kind: 'bookOptions' } }, ctx)).toBe(false);
      expect(compileRow.done({ ...w.s, typographyPending: true }, ctx)).toBe(false);
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'reveals both kinds of isolated line in one spread and clears them without losing the short endings',
    () => {
      begin(w, 'edit');
      for (const action of ACTIONS.edit) action.run(w);
      for (const action of ACTIONS.quotes) action.run(w);
      w.setPageNumbers();
      const starter = begin(w, 'inspect');
      const ctx = w.ctx(starter);
      const inspect = step('inspect');
      // The sample opens with the guard off, so the lines are already isolated.
      expect(starter.volumeSettings!.layout.widow_orphan_control).toBe(false);
      const unguarded = starter.diagnostics!;
      // Other isolated lines can come before the pair; the inspect step points at the pair.
      const pair = unguarded.widows_and_orphans.findIndex((line) => line.page === M.expected.widowPage);
      expect(pair).toBeGreaterThanOrEqual(0);
      expect(unguarded.widows_and_orphans.slice(pair, pair + 2)).toMatchObject([
        { kind: 'widow', page: M.expected.widowPage },
        { kind: 'orphan', page: M.expected.orphanPage },
      ]);
      expect(breakExamples(unguarded, 1)).toEqual(unguarded.widows_and_orphans.slice(pair, pair + 2));
      for (const issue of unguarded.widows_and_orphans) {
        expect(issue.bounds).toBeTruthy();
        const { top, left, width, height } = issue.bounds!;
        expect(width).toBeGreaterThan(0);
        expect(height).toBeGreaterThan(0);
        expect(left + width).toBeLessThanOrEqual(1);
        expect(top + height).toBeLessThanOrEqual(1);
      }
      expect(latchRows(inspect, 0, w.s, ctx)).toBe(0);
      w.openInspector();
      expect(latchRows(inspect, 0, w.s, ctx)).toBe(1);
      w.expandWidows();
      const beforeJump = w.s;
      expect(latchRows(inspect, 1, w.s, ctx)).toBe(2);
      const waiting = { latched: 2, skipped: [] };
      // Never inspect a stale list even if its spread is already on screen.
      const pending = { ...beforeJump, typographyPending: true, activeSpreadPage: M.expected.widowPage };
      expect(checkRows(inspect, waiting, pending, ctx, beforeJump).latched).toBe(2);
      // No link to follow in an already clean layout. The learner can still turn the guard on.
      const clean = { ...beforeJump, diagnostics: { ...unguarded, widows_and_orphans: [] } };
      expect(latchRows(inspect, 2, clean, ctx)).toBe(3);
      for (const index of [pair, pair + 1]) {
        w.showBreak(index);
        expect(latchRows(inspect, 2, w.s, ctx)).toBe(3);
        expect(latchRows(inspect, 2, { ...w.s, canvasView: 'edit' }, ctx)).toBe(2);
        expect(latchRows(inspect, 2, { ...w.s, typographyPending: true }, ctx)).toBe(2);
      }
      const shown = w.s;

      w.setWidowControl(true);
      // The optimistic switch moves before the engine retires the old layout.
      expect(latchRows(inspect, 3, { ...shown, volumeSettings: w.s.volumeSettings }, ctx)).toBe(3);
      expect(latchRows(inspect, 3, w.s, ctx)).toBe(4);
      const restored = w.compile();
      expect(latchRows(inspect, 4, w.s, ctx)).toBe(5);
      // Losing protection again asks for the switch, without replaying the discovery.
      const stale = { ...beforeJump, diagnostics: null };
      const undone = checkRows(inspect, { latched: 5, skipped: [] }, stale, ctx, w.s);
      expect(inspect.rows[undone.latched].id).toBe('inspect.enableWidowControl');

      // A book that already has the guard on is asked to turn it off only to show the lines.
      const show = row('inspect.showBreak');
      expect(show.done(w.s, ctx)).toBe(false);
      const onTab = { ...w.s, ribbonTab: 'typeset' as const, ribbonSheetOpen: true };
      for (const phone of [false, true]) {
        expect(says(show, onTab, { phone })[0]).toBe('tutorial.row.disableWidowControl');
        const ring = targets(show, w.s, { phone });
        expect(ring).toContain('ribbon-tab-typeset');
        expect(ring).not.toContain('ribbon-compile-book');
      }
      for (const earlier of ['inspect.openInspector', 'inspect.expandWidows']) {
        expect(says(row(earlier), onTab)).not.toContain('tutorial.row.disableWidowControl');
      }
      expect(restored.widows_and_orphans).toEqual([]);
      // The guard can move a line onto a short ending, but each one stays on its page.
      const endings = (d: BookDiagnostics) => d.short_trailing_pages.map(({ node_id, page }) => ({ node_id, page }));
      expect(endings(restored)).toEqual(endings(unguarded));
      expect(restored.total_pages).toBe(M.expected.totalPages);
      expect(restored.signature_plan.total_sheets).toBe(M.expected.totalSheets);
      w.setWidowControl(false);
      expect(show.cues(w.s, { phone: false })).toEqual([expect.objectContaining({
        target: 'inspector-compile-btn',
        say: expect.objectContaining({ params: { command: 'typeset.compileBook' } }),
        equals: ['ribbon-compile-book'],
      })]);
      w.compile();
      w.showBreak();
      expect(show.done(w.s, ctx)).toBe(true);
    },
    COMPILE_TIMEOUT_MS,
  );

  it('guides a direct jump to a facing pair but explains the spread the reader chose', () => {
    begin(w, 'inspect');
    w.setWidowControl(false);
    const diagnostics = w.compile();
    w.openInspector();
    w.expandWidows();
    const issues = diagnostics.widows_and_orphans;
    const inspector = [...step('inspect').rows, ...step('endings').rows]
      .filter((r) => !['inspect.openInspector', 'inspect.enableWidowControl', 'inspect.compileRestored'].includes(r.id));
    expect(inspector).toHaveLength(6);
    for (const action of inspector) {
      const section = action.id.startsWith('endings.') ? 'trailing' : 'widows';
      const closed = { ...w.s, inspectorOpen: false };
      const collapsed = { ...w.s, inspectorOpenSections: [] };
      const stale = { ...w.s, diagnostics: null };
      for (const phone of [true, false]) {
        expect(says(action, closed, { phone })).toEqual(['tutorial.row.openInspector']);
        expect(targets(action, closed, { phone })).toEqual(['status-inspector-toggle']);
        expect(targets(action, stale, { phone })).toEqual(['inspector-compile-btn']);
        expect(action.cues(collapsed, { phone })).toEqual([expect.objectContaining({
          target: `inspector-tab-${section}`,
          say: { key: 'tutorial.row.open', params: { name: `inspector.tab.${section}` } },
        })]);
      }
    }
    const pair = breakExamples(diagnostics, 1);
    expect(pair.map((line) => line.kind)).toEqual(['widow', 'orphan']);
    expect(targets(row('inspect.showBreak'), w.s)[0]).toBe(`widow-page-${issues.indexOf(pair[0])}`);
    for (const line of issues) {
      const visible = breakExamples(diagnostics, line.page);
      expect(visible).toContain(line);
      for (const shown of visible) expect(Math.abs(shown.page - line.page)).toBeLessThanOrEqual(1);
    }
    expect(breakExamples({ ...diagnostics, widows_and_orphans: [] }, 1)).toEqual([]);
  }, COMPILE_TIMEOUT_MS);

  it(
    'recognizes a short ending on either side of its current spread',
    () => {
      const starter = begin(w, 'endings');
      const ctx = w.ctx(starter);
      const seeRow = row('endings.showShortPage');
      expect(starter.diagnostics!.short_trailing_pages).toHaveLength(M.expected.shortTrailing);
      // This visit starts on the first spread, so seeing a short page takes the learner's click.
      expect(seeRow.done(w.s, ctx)).toBe(false);
      for (const { page } of starter.diagnostics!.short_trailing_pages) {
        // Either page of the spread that holds the short page shows it.
        const facing = page % 2 === 0 ? page + 1 : page - 1;
        expect(seeRow.done({ ...w.s, activeSpreadPage: page }, ctx)).toBe(true);
        expect(seeRow.done({ ...w.s, activeSpreadPage: facing }, ctx)).toBe(true);
        expect(seeRow.done({ ...w.s, activeSpreadPage: page, canvasView: 'edit' }, ctx)).toBe(false);
      }
      expect(seeRow.done({ ...w.s, activeSpreadPage: 3 }, ctx)).toBe(false);
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'ticks Preview only for a preview made in this visit that resolves a chapter',
    () => {
      const report = book.nudge(true);
      const meta = {} as InspectorNudgeState['meta'];
      const previewRow = row('endings.previewTighten');
      // A preview kept from an earlier visit is already in the starter: it does not count.
      w.set({ inspectorNudgeState: { report, meta } });
      const starter = begin(w, 'endings');
      const ctx = w.ctx(starter);
      expect(previewRow.done(w.s, ctx)).toBe(false);

      const fresh = { ...report };
      expect(previewRow.done({ ...w.s, inspectorNudgeState: { report: fresh, meta } }, ctx)).toBe(true);
      const unresolved = { ...report, actions: report.actions.map((a) => ({ ...a, resolved: false })) };
      expect(previewRow.done({ ...w.s, inspectorNudgeState: { report: unresolved, meta } }, ctx)).toBe(false);
      const applied = { ...report, dry_run: false };
      expect(previewRow.done({ ...w.s, inspectorNudgeState: { report: applied, meta } }, ctx)).toBe(false);
      w.set({ inspectorNudgeState: null });
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'lets a resolved ending bypass only missing pages, independently of the page break lesson',
    () => {
      const st = step('endings');
      w.setWidowControl(true);
      const starter = begin(w, 'endings');
      const ctx = () => w.ctx(starter);
      w.openInspector();
      w.expandTrailing();
      const latched = latchRows(st, 0, w.s, ctx());
      expect(latched).toBe(1);
      const before = w.s;
      w.tightenSpacing();
      const shortcut = checkRows(st, { latched, skipped: [] }, w.s, ctx());
      expect(shortcut).toEqual({ latched: st.rows.length, skipped: [latched, latched + 1] });
      expect(latchRows(st, 0, w.s, ctx())).toBe(st.rows.length);
      expect(checkRows(st, shortcut, before, ctx())).toEqual({ latched, skipped: [] });
      // No short page is left to see or preview.
      expect(w.s.diagnostics!.short_trailing_pages).toHaveLength(0);
      expect(row('endings.showShortPage').done(w.s, ctx())).toBe(false);
      expect(row('endings.previewTighten').done(w.s, ctx())).toBe(false);
      expect(latchRows(st, latched, w.s, ctx())).toBe(st.rows.length);
      expect(rowsSkipped(st, latched, w.s, ctx()).map((i) => st.rows[i].id)).toEqual([
        'endings.showShortPage',
        'endings.previewTighten',
      ]);
      // In order, nothing is skipped.
      expect(rowsSkipped(st, st.rows.length, w.s, ctx())).toEqual([]);
      // Only a step's last row can complete it.
      for (const s of STEPS) {
        s.rows.slice(0, -1).forEach((r) => expect(r.completesStep, r.id).toBeUndefined());
      }
      // Returning to a book with both endings fixed still teaches page breaks.
      const revisit = w.ctx(begin(w, 'inspect'));
      const inspect = step('inspect');
      let completed = latchRows(inspect, 0, w.s, revisit);
      expect(completed).toBe(0);
      // The guard is on by now, so the learner turns it off to see the lines again.
      const revisitActions = [
        ...ACTIONS.inspect.slice(0, 2),
        { run: (x: Walk) => x.setWidowControl(false), latched: 2 },
        { run: (x: Walk) => x.compile(), latched: 2 },
        ...ACTIONS.inspect.slice(2),
      ];
      for (const action of revisitActions) {
        action.run(w);
        completed = latchRows(inspect, completed, w.s, revisit);
        expect(completed).toBe(action.latched);
      }
      expect(completed).toBe(inspect.rows.length);
      const clear = begin(w, 'endings');
      expect(latchRows(st, 0, w.s, w.ctx(clear))).toBe(st.rows.length);
      expect(changedEndings(clear, w.s)).toBeUndefined();
      expect(w.s.diagnostics!.short_trailing_pages).toHaveLength(0);
      expect(w.s.diagnostics!.widows_and_orphans).toHaveLength(0);
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'resolves both short trailing pages with Tighten spacing in the endings step without changing pages or sheets',
    () => {
      w.setWidowControl(true);
      const starter = begin(w, 'endings');
      const ctx = w.ctx(starter);
      const tightenRow = row('endings.tightenSpacing');
      expect(tightenRow.done(w.s, ctx)).toBe(false);

      const dry = book.nudge(true);
      const { shortTrailing, totalPages, totalSheets } = M.expected;
      const checkReport = (r: NudgeReport) => {
        expect(r.before_short_trailing).toBe(shortTrailing);
        expect(r.after_short_trailing).toBe(0);
        expect([r.before_pages, r.after_pages]).toEqual([totalPages, totalPages]);
        expect([r.before_sheets, r.after_sheets]).toEqual([totalSheets, totalSheets]);
        expect(r.actions).toHaveLength(shortTrailing);
        expect(r.actions.every((a) => a.resolved)).toBe(true);
      };
      checkReport(dry);
      expect(Object.keys(book.settings().layout.chapter_overrides)).toHaveLength(0);

      w.openInspector();
      w.expandTrailing();
      expect(changedEndings(starter, w.s)).toBeUndefined();
      const applied = w.tightenSpacing();
      checkReport(applied);
      const chapters = applied.actions.map((action) => action.node_id);
      expect(changedEndings(starter, w.s)).toEqual({ before: shortTrailing, after: 0, chapters });
      expect(changedEndings(starter, { ...w.s, typographyPending: true })).toBeUndefined();
      // Only changes to previously short chapters that actually resolved are evidence.
      const [remaining] = starter.diagnostics!.short_trailing_pages;
      const partial = { ...w.s, diagnostics: { ...w.s.diagnostics!, short_trailing_pages: [remaining] } };
      expect(changedEndings(starter, partial)).toEqual({
        before: shortTrailing, after: 1, chapters: chapters.filter((id) => id !== remaining.node_id),
      });
      expect(tightenRow.done(partial, ctx)).toBe(true);
      const different = {
        ...partial,
        diagnostics: { ...partial.diagnostics, short_trailing_pages: [{ ...remaining, node_id: Math.max(...chapters) + 1 }] },
      };
      expect(changedEndings(starter, different)).toBeUndefined();
      expect(tightenRow.done(different, ctx)).toBe(false);
      const unchanged = { ...partial, volumeSettings: starter.volumeSettings };
      expect(tightenRow.done(unchanged, ctx)).toBe(false);
      expect(changedEndings(starter, unchanged)).toBeUndefined();
      expect(w.s.diagnostics!.short_trailing_pages).toHaveLength(0);
      expect(w.s.diagnostics!.total_pages).toBe(totalPages);
      expect(Object.keys(w.s.volumeSettings!.layout.chapter_overrides)).toHaveLength(shortTrailing);
      expect(tightenRow.done(w.s, ctx)).toBe(true);
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'imposes 2 signatures of 4 sheets with no blanks after the impose step, and counts only sheets imposed with the sewing marks',
    () => {
      const starter = begin(w, 'impose');
      const ctx = () => w.ctx(starter);
      const sewingRow = row('impose.setSewingMarks');
      const imposeRow = row('impose.imposeSheets');
      expect(w.s.imposedOutput).toBeNull();
      expect(sewingRow.done(w.s, ctx())).toBe(false);
      expect(imposeRow.done(w.s, ctx())).toBe(false);

      // Sheets imposed before the sewing change stay on screen but stop counting once it lands.
      // (Alone the row passes here; it waits behind the sewing row, which latches first.)
      w.impose();
      const oldSheets = w.s.imposedOutput;
      expect(imposeRow.done(w.s, ctx())).toBe(true);
      w.openModal('imposeOptions');
      w.setSewingMarks();
      expect(sewingRow.done(w.s, ctx())).toBe(true);
      w.closeModal();
      expect(w.s.imposedOutput).not.toBeNull();
      expect(imposeRow.done(w.s, ctx())).toBe(false);

      const imposed = w.impose();
      expect(imposed.plan?.sheets_per_sig).toEqual([4, 4]);
      expect(sewingExample(w.s)).toBe(7);
      expect(sewingExample({ ...w.s, imposedOutput: oldSheets })).toBeNull();
      expect(sewingExample({ ...w.s, impositionPending: true })).toBeNull();
      const output = w.s.imposedOutput!;
      for (const [back, mode, expected] of [
        [true, 'fronts_only', null], [true, 'backs_only', 4], [true, 'manual_duplex', 12],
        [false, 'backs_only', null], [false, 'fronts_only', 3], [false, 'duplex', 6],
      ] as const) {
        const imposedOutput = {
          ...output,
          imposition: { ...output.imposition, duplex_mode: mode, reverse_manual_backs: true },
          imposition_summary: { ...output.imposition_summary, centerfold_is_back: back },
        };
        expect(sewingExample({ ...w.s, imposedOutput })).toBe(expected);
      }
      expect(imposed.plan?.total_sheets).toBe(M.expected.totalSheets);
      expect(imposed.plan?.blank_pages).toBe(M.expected.blankPages);
      expect(imposed.outputPdfPages).toBe(2 * M.expected.totalSheets);
      expect(imposeRow.done(w.s, ctx())).toBe(true);
      expect(imposeRow.done({ ...w.s, imposedOutput: oldSheets }, ctx())).toBe(false);
      expect(imposeRow.done({ ...w.s, canvasView: 'spread' }, ctx())).toBe(false);
      expect(imposeRow.done({ ...w.s, impositionPending: true }, ctx())).toBe(false);
      expect(imposeRow.done({ ...w.s, reimposeOwed: true }, ctx())).toBe(false);
    },
    COMPILE_TIMEOUT_MS,
  );

  it(
    'lists only the image notes in the check of the export step, which Print Sheets PDF opens and Download answers',
    () => {
      w.setWidowControl(true);
      w.tightenSpacing();
      w.setSewingMarks();
      const starter = begin(w, 'export');
      const ctx = w.ctx(starter);
      const download = row('export.chooseCommand');
      const anyway = row('export.downloadAnyway');
      expect(download.done(w.s, ctx)).toBe(false);
      expect(anyway.done(w.s, ctx)).toBe(false);

      const lesson = step('export');
      const start = { latched: 0, skipped: [] };
      w.openModal('commandPalette');
      const searching = checkRows(lesson, start, w.s, ctx);
      expect(searching.latched).toBe(1);
      w.closeModal();
      expect(checkRows(lesson, searching, w.s, ctx)).toEqual(start);
      w.requestImposedExport();
      const confirming = checkRows(lesson, start, w.s, ctx);
      expect(confirming.latched).toBe(2);
      expect(checkRows(lesson, confirming, { ...w.s, exportPreflight: null }, ctx)).toEqual(start);
      const notes = w.exportNotes();
      expect(notes.textDrafts).toBe(0);
      expect(notes.shortTrailing).toBe(0);
      expect(notes.widows).toBe(0);
      expect(notes.images).toHaveLength(M.expected.imageWarnings);
      // The sample's printer is not checked: the check shows that in its own Printer row.
      expect(notes.engine.map((n) => n.code)).toEqual(['printer_not_checked']);
      expect(w.s.exportPreflight?.kind).toBe('imposed');
      expect(download.done(w.s, ctx)).toBe(true);
      expect(anyway.done(w.s, ctx)).toBe(false);

      w.confirmExportPreflight();
      expect(w.s.exportedImposedPdfCount).toBe(starter.exportedImposedPdfCount + 1);
      expect(download.done(w.s, ctx)).toBe(true);
      expect(anyway.done(w.s, ctx)).toBe(true);
    },
    COMPILE_TIMEOUT_MS,
  );
});

describe('the inspect starter on a store holding the real diagnostics', () => {
  let book: SampleBook;
  let diagnostics: BookDiagnostics;

  beforeAll(() => {
    book = new SampleBook();
    diagnostics = book.compile();
  }, COMPILE_TIMEOUT_MS);

  afterAll(() => book?.free());

  async function compiledStore() {
    const handle = createStudioStore({
      createClient: async () => createMockClient(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle.store.getState().connectClient();
    handle.store.setState({
      structure: book.structure(),
      volumeSettings: book.settings(),
      diagnostics,
      compileState: 'ready',
    });
    return handle;
  }

  it('expands Short Trailing Pages on the first inspector open without the starter', async () => {
    expect(diagnostics.short_trailing_pages).toHaveLength(M.expected.shortTrailing);
    const handle = await compiledStore();
    handle.store.getState().openInspector();
    expect(handle.store.getState().inspectorOpenSections).toContain('trailing');
    handle.dispose();
  });

  it('keeps both inspector sections closed so opening the inspector latches only that row', async () => {
    const handle = await compiledStore();
    await step('inspect').starter(handle.store.getState, M, () => true);
    const starter = handle.store.getState();
    handle.store.getState().openInspector();
    const opened = handle.store.getState();
    expect(opened.inspectorOpen).toBe(true);
    expect(opened.inspectorOpenSections).toEqual([]);
    const ctx: CheckContext = { starter, manifest: M };
    expect(latchRows(step('inspect'), 0, opened, ctx)).toBe(1);
    handle.dispose();
  });
});

it('leaves a different PDF review via its dismiss button before asking to reopen Search', () => {
  const base = freshStudioSlice();
  const open = row('export.open');
  const ctx = { starter: base, manifest: M };
  for (const exportPreflight of [
    { kind: 'reading' }, { kind: 'imposed', delivery: { type: 'all_signatures_zip' } },
    { kind: 'imposed', delivery: { type: 'signature', signatureIndex: 0 } },
  ] as const) {
    const wrong = { ...base, exportPreflight };
    expect(open.done(wrong, ctx)).toBe(false);
    for (const phone of [true, false]) {
      expect(says(open, wrong, { phone })).toEqual(['tutorial.row.closeOtherReview']);
      expect(targets(open, wrong, { phone })).toEqual(['preflight-dismiss']);
      expect(targets(open, base, { phone })).toEqual(['btn-command-palette']);
    }
  }
  expect(says(open, base)).toEqual(['tutorial.row.openSearch']);
});

it('leads back through the row that opened a dialog while the dialog a row works in is closed', () => {
  const base = freshStudioSlice();
  const inside: Record<string, [string, Partial<TutorialSlice>]> = {
    'typeset.setPageNumbers': ['typeset.openBookOptions', { activeModal: { kind: 'bookOptions' } }],
    'impose.setSewingMarks': ['impose.openImposeOptions', { activeModal: { kind: 'imposeOptions' } }],
  };
  for (const [id, [opener, open]] of Object.entries(inside)) {
    for (const phone of [false, true]) {
      for (const ribbonTab of ['edit', 'typeset', 'impose'] as const) {
        const closed = { ...base, ribbonTab, ribbonSheetOpen: true };
        expect(row(id).cues(closed, { phone })).toEqual(row(opener).cues(closed, { phone }));
      }
      const select = targets(row(id), { ...base, ...open }, { phone });
      expect(select[0]).toMatch(/^select-.+-.+/);
      expect(select).not.toContain(targets(row(opener), base, { phone })[0]);
    }
  }
});

describe('tutorial rows on a learner walk through the real engine', () => {
  let book: SampleBook;

  beforeAll(() => {
    book = new SampleBook();
  }, COMPILE_TIMEOUT_MS);

  afterAll(() => book?.free());

  it(
    'ticks no row on a step starter, each row with its own action and in order, and never unlatches',
    () => {
      const w = new Walk(book);
      for (const st of STEPS) {
        STARTERS[st.id](w);
        const starter = w.s;
        const seen: Array<[TutorialSlice, CheckContext]> = [[starter, w.ctx(starter)]];
        let progress: RowProgress = { latched: 0, skipped: [] };
        let latched = latchRows(st, 0, starter, w.ctx(starter));
        expect(latched, `${st.id}: a row ticked with no action`).toBe(0);
        expect(st.rows[0].done(starter, w.ctx(starter)), st.rows[0].id).toBe(false);

        for (const action of ACTIONS[st.id]) {
          const previous = w.s;
          action.run(w);
          progress = checkRows(st, progress, w.s, w.ctx(starter), previous);
          expect(progress.latched, action.does).toBe(action.latched);
          seen.push([w.s, w.ctx(starter)]);
          const next = latchRows(st, latched, w.s, w.ctx(starter));
          expect(next, `${st.id} after "${action.does}"`).toBe(action.latched);
          // One action ticks at most one row: the next row fails where its predecessor latched.
          expect(next - latched, `${st.id} after "${action.does}"`).toBeLessThanOrEqual(1);
          latched = next;
        }
        expect(latched, `${st.id} finishes`).toBe(st.rows.length);

        // Replay every earlier snapshot during the completion delay. The lesson retains
        // its events, but the first result no longer present must become current again.
        for (const [index, [earlier, ctx]] of seen.entries()) {
          let restored = checkRows(st, progress, earlier, ctx, w.s);
          const lost = st.rows.findIndex((r) =>
            (r.recheck === true || r.recheck?.(earlier, w.s, () => true)) && !r.done(earlier, ctx));
          expect(restored.latched, st.id).toBe(lost < 0 ? st.rows.length : lost);
          // Recover through the same real transitions, including invalidated diagnostics
          // between a setting change and its compile.
          for (let i = index + 1; i < seen.length; i += 1) {
            restored = checkRows(st, restored, seen[i][0], seen[i][1], seen[i - 1][0]);
          }
          expect(restored).toEqual(progress);
        }

        // latchRows, on every state of the step and every latched count: never lower, never past
        // a failing row unless that row is one rowsSkipped names, and it stops at the first row
        // that fails.
        for (const [s, ctx] of seen) {
          for (let from = 0; from <= st.rows.length; from += 1) {
            const n = latchRows(st, from, s, ctx);
            const skipped = rowsSkipped(st, from, s, ctx);
            expect(n).toBeGreaterThanOrEqual(from);
            for (let i = from; i < n; i += 1) expect(st.rows[i].done(s, ctx) || skipped.includes(i)).toBe(true);
            if (n < st.rows.length) expect(st.rows[n].done(s, ctx)).toBe(false);
          }
        }
      }
    },
    COMPILE_TIMEOUT_MS,
  );
});
