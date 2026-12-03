import { describe, expect, it } from 'vitest';
import { TUTORIAL_STEP_COUNT } from '@/state/studioStore';
import {
  DIALOG_BODIES,
  keepClearForStep,
  NO_DOM_FLAGS,
  resolveStep,
  STEP,
  type StepFlags,
  TOUR_KEEP_CLEAR,
  TOUR_STEP_TITLES,
  type TourStudioSlice,
} from './tourSteps';

const FLAGS: StepFlags = {
  ...NO_DOM_FLAGS,
  markerRemoved: false,
  sawImages: false,
  sawSignaturesMap: false,
  sawInspector: false,
  seenViews: new Set(),
};

function studio(patch: Partial<TourStudioSlice> = {}): TourStudioSlice {
  return {
    structure: null,
    isPdfProject: false,
    previewSpreadPage: 1,
    activeSpreadPage: 1,
    smartTypographyCount: 0,
    canvasView: 'spread',
    leftPaneOpen: true,
    rightToolPanel: null,
    ribbonTab: 'impose',
    renamedNodeCount: 0,
    selectedNodeId: null,
    compileState: 'idle',
    diagnostics: null,
    bookOptionsOpen: false,
    sawBookOptions: false,
    inspectorOpen: false,
    imagesModalOpen: false,
    imposedOutput: null,
    imposeOptionsOpen: false,
    sawImposeOptions: false,
    signaturesDialogOpen: false,
    exportedArchiveCount: 0,
    commandPaletteOpen: false,
    sawCommandPaletteSearch: false,
    switchCanvasView: () => {},
    setRibbonTab: () => {},
    setCanvasView: () => {},
    ...patch,
  };
}

const IMPOSED = { imposedOutput: {} as TourStudioSlice['imposedOutput'] };

describe('tourSteps', () => {
  it('has one title per step, in the count the store declares', () => {
    expect(Object.keys(STEP)).toHaveLength(TUTORIAL_STEP_COUNT);
    expect(TOUR_STEP_TITLES).toHaveLength(TUTORIAL_STEP_COUNT);
    expect(Object.values(STEP)).toEqual(Array.from({ length: TUTORIAL_STEP_COUNT }, (_, i) => i));
  });

  it('keeps the navigation pane clear on Step 1 and the pane, manuscript, canvas pill and Impose empty card clear on Steps 2-10', () => {
    expect(TOUR_KEEP_CLEAR).toEqual([
      '[data-testid="left-pane"]',
      '[data-testid="manuscript-column"]',
      '[data-q-canvas-pill]',
      '[data-q-empty-card]',
    ]);
    expect(keepClearForStep(STEP.turnPage)).toEqual(['[data-testid="left-pane"]']);
    for (let i = 1; i < TUTORIAL_STEP_COUNT; i += 1) {
      expect(keepClearForStep(i)).toEqual(TOUR_KEEP_CLEAR);
    }
  });

  it('rings the controls that tourLayout.test.ts places the card for on steps 2, 5, 7, 8, 9 and 10', () => {
    const rings: Array<[number, Partial<TourStudioSlice>, Partial<StepFlags>, string]> = [
      [STEP.editText, { canvasView: 'edit', ribbonTab: 'edit' }, { markerRemoved: true }, 'ribbon-smart-typography'],
      [STEP.images, { ribbonTab: 'edit' }, {}, 'ribbon-open-images'],
      [STEP.images, {}, {}, 'ribbon-tab-edit'],
      [STEP.views, {}, {}, 'view-mode-edit'],
      [STEP.statusAndHealth, {}, {}, 'status-inspector-toggle'],
      [STEP.statusAndHealth, { inspectorOpen: true }, {}, 'craft-inspector-close'],
      [STEP.save, { ribbonTab: 'file' }, {}, 'ribbon-export-archive'],
      [STEP.save, {}, {}, 'ribbon-tab-file'],
      [STEP.quickFind, {}, {}, 'btn-command-palette'],
    ];
    for (const [index, patch, flags, testId] of rings) {
      const step = resolveStep(index, studio(patch), { ...FLAGS, ...flags });
      expect(step.selectors[0]).toBe(`[data-testid="${testId}"]`);
    }
  });

  it('walks the impose step through Impose Sheets, Impose Options, then the Signatures Map', () => {
    const impose = resolveStep(STEP.impose, studio(), FLAGS);
    expect(impose.selectors[0]).toContain('ribbon-impose-view');
    expect(impose.checks?.map((c) => c.done)).toEqual([false, false, false]);

    const options = resolveStep(STEP.impose, studio(IMPOSED), FLAGS);
    expect(options.selectors).toEqual(['[data-testid="ribbon-impose-options"]']);
    expect(options.done).toBe(false);

    const optionsOpen = resolveStep(
      STEP.impose,
      studio({ ...IMPOSED, imposeOptionsOpen: true, sawImposeOptions: true }),
      FLAGS,
    );
    expect(DIALOG_BODIES.has(optionsOpen.body)).toBe(true);
    expect(optionsOpen.done).toBe(false);

    const map = resolveStep(STEP.impose, studio({ ...IMPOSED, sawImposeOptions: true }), FLAGS);
    expect(map.selectors[0]).toContain('ribbon-signatures-map');
    expect(map.done).toBe(false);

    const mapSeen = { ...FLAGS, sawSignaturesMap: true };
    const mapOpen = studio({ ...IMPOSED, sawImposeOptions: true, signaturesDialogOpen: true });
    expect(resolveStep(STEP.impose, mapOpen, mapSeen).done).toBe(false);
    const mapClosed = studio({ ...IMPOSED, sawImposeOptions: true });
    expect(resolveStep(STEP.impose, mapClosed, mapSeen).done).toBe(true);
  });

  it('highlights telemetry separately from Craft Inspector and completes once Craft Inspector closes', () => {
    const initial = resolveStep(STEP.statusAndHealth, studio(), FLAGS);
    expect(initial.infoSelector).toBe('[data-testid="status-telemetry"]');
    expect(initial.selectors).toEqual(['[data-testid="status-inspector-toggle"]']);
    expect(initial.done).toBe(false);

    const open = resolveStep(
      STEP.statusAndHealth,
      studio({ inspectorOpen: true }),
      { ...FLAGS, sawInspector: true },
    );
    expect(open.infoSelector).toBeUndefined();
    expect(open.selectors[0]).toBe('[data-testid="craft-inspector-close"]');
    expect(open.body).toBe('tour.stepStatus.bodyOpen');
    expect(open.done).toBe(false);

    const closed = resolveStep(STEP.statusAndHealth, studio(), { ...FLAGS, sawInspector: true });
    expect(closed.done).toBe(true);
  });

  it('completes Quick Find only after a search, with its own guidance while the palette is open', () => {
    const closed = resolveStep(STEP.quickFind, studio(), FLAGS);
    expect(closed.done).toBe(false);
    expect(closed.selectors).toEqual(['[data-testid="btn-command-palette"]']);

    const open = resolveStep(STEP.quickFind, studio({ commandPaletteOpen: true }), FLAGS);
    expect(open.done).toBe(false);
    expect(open.selectors).toEqual(['[data-testid="command-palette-input"]']);
    expect(DIALOG_BODIES.has(open.body)).toBe(true);

    const searched = resolveStep(
      STEP.quickFind,
      studio({ commandPaletteOpen: true, sawCommandPaletteSearch: true }),
      FLAGS,
    );
    expect(searched.done).toBe(true);
    expect(DIALOG_BODIES.has(searched.body)).toBe(true);
  });

  it('guides the user to open the left pane on Step 3 when it starts closed on narrow screens', () => {
    const structure = {
      tree: [{ id: 10, title: 'Chapter III (draft)' }],
      volumes: [],
    } as unknown as TourStudioSlice['structure'];

    const closedPane = resolveStep(
      STEP.structure,
      studio({ structure, ribbonTab: 'structure', leftPaneOpen: false }),
      FLAGS,
    );
    expect(closedPane.body).toBe('tour.step3.bodyOpenPane');
    expect(closedPane.selectors).toEqual(['[data-testid="toggle-left-pane"]']);

    const openPane = resolveStep(
      STEP.structure,
      studio({ structure, ribbonTab: 'structure', leftPaneOpen: true }),
      FLAGS,
    );
    expect(openPane.body).toBe('tour.step3.bodySelect');
    expect(openPane.selectors).toEqual(['[data-testid="tree-node-10"]']);
  });

  it('uses touch-appropriate tour wording on coarse touch pointers', () => {
    const touchFlags = { ...FLAGS, coarsePointer: true };
    expect(resolveStep(STEP.turnPage, studio(), touchFlags).body).toBe('tour.step1.bodyTouch');
    expect(resolveStep(STEP.quickFind, studio(), touchFlags).body).toBe('tour.step9.bodyTouch');
    const done = resolveStep(
      STEP.quickFind,
      studio({ commandPaletteOpen: true, sawCommandPaletteSearch: true }),
      touchFlags,
    );
    expect(done.body).toBe('tour.step9.bodyDoneTouch');
    expect(DIALOG_BODIES.has(done.body)).toBe(true);
  });
});
