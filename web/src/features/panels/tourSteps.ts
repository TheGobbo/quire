import type { MessageKey } from '@/i18n';
import type { CanvasViewMode, StudioStore } from '@/state/studioStore';

/** Step indexes, in tour order. TUTORIAL_STEP_COUNT in the store must match the length. */
export const STEP = {
  turnPage: 0,
  editText: 1,
  structure: 2,
  typeset: 3,
  images: 4,
  impose: 5,
  views: 6,
  statusAndHealth: 7,
  save: 8,
  quickFind: 9,
} as const;

const STEP_TITLES: Record<keyof typeof STEP, MessageKey> = {
  turnPage: 'tour.step1.title',
  editText: 'tour.step2.title',
  structure: 'tour.step3.title',
  typeset: 'tour.step4.title',
  images: 'tour.step6.title',
  impose: 'tour.step7.title',
  views: 'tour.stepViews.title',
  statusAndHealth: 'tour.stepStatus.title',
  save: 'tour.step8.title',
  quickFind: 'tour.step9.title',
};

/** Step titles in tour order, for the welcome card's preview of the walkthrough. */
export const TOUR_STEP_TITLES: readonly MessageKey[] = (
  Object.keys(STEP) as Array<keyof typeof STEP>
)
  .sort((a, b) => STEP[a] - STEP[b])
  .map((k) => STEP_TITLES[k]);

/** Bodies written for a dialog the step itself opens; any other open dialog gets the generic hint. */
export const DIALOG_BODIES: ReadonlySet<MessageKey> = new Set<MessageKey>([
  'tour.step2.bodyQuotes',
  'tour.step3.bodyDialogOpen',
  'tour.step4.bodyOptionsOpen',
  'tour.step6.bodyOpen',
  'tour.step7.bodyOptionsOpen',
  'tour.step7.bodyMapOpen',
  'tour.stepStatus.bodyOpen',
  'tour.step9.bodyOpen',
  'tour.step9.bodyDone',
  'tour.step9.bodyDoneTouch',
]);

/** How long a just-completed step stays still, with its ticks drawn, before the tour moves on. */
export const CELEBRATE_MS = 1100;

export interface ResolvedStep {
  title: MessageKey;
  body: MessageKey;
  /** CSS selector(s) for the exact clickable control to ring (first visible wins). */
  selectors: string[];
  /** Optional non-interactive visual readout to outline separately from the clickable control. */
  infoSelector?: string;
  /** Optional compact checklist for multi-part steps. */
  checks?: Array<{ label: MessageKey; done: boolean }>;
  /** True when the user has completed this step through the real UI. */
  done: boolean;
  /** Move on once when the step goes from not-done to done while it is showing. */
  autoAdvance?: boolean;
}

/**
 * Regions the floating card never covers, besides the ringed target: the navigation pane (view
 * tabs, tree, exclude toggles), the manuscript block open in its editor (as the paragraph Step 2
 * asks to fix), the canvas pill (page and zoom controls), and the empty-state Impose card of an
 * un-imposed Sheets view. The rest of the manuscript may sit under the card. When no floating
 * spot clears them all, the card becomes the top banner (see `computeLayout`).
 */
const DOCKED_TOOL_PANELS: readonly string[] = [
  '[data-testid="craft-inspector"]:not([data-q-slot="dialog"])',
  '[data-testid="smart-typography-dialog"]:not([data-q-slot="dialog"])',
  '[data-testid="find-replace-dialog"]:not([data-q-slot="dialog"])',
];

export const TOUR_KEEP_CLEAR: readonly string[] = [
  '[data-testid="left-pane"]',
  ...DOCKED_TOOL_PANELS,
  '[data-testid^="block-card-"]:has([data-testid^="block-editor-"])',
  '[data-q-canvas-pill]',
  '[data-q-empty-card]',
];

/**
 * Regions the card keeps clear only while it can still sit at the normal gap from its target:
 * the block holding focus, with its tools shown. A card pushed far off its target to spare them
 * reads worse than one that covers part of them.
 */
export const TOUR_KEEP_CLEAR_NEAR: readonly string[] = ['[data-testid^="block-card-"]:focus-within'];

/** Step 2 works on the chapter's first paragraph through save and Smart Typography preview. */
const STEP2_PARAGRAPH = '[data-testid^="block-card-"][data-testid$="-0"]';

/**
 * Regions guarded on a step: `strict` ones are never covered, `yielding` ones only near the
 * target (see `computeLayout`). Step 1 (Spread intro) only guards the left pane and docked panels
 * so exploring the Edit tab never shifts the ribbon down; Step 2 also guards its paragraph after
 * focus leaves it.
 */
export function keepClearForStep(stepIndex: number): {
  strict: readonly string[];
  yielding: readonly string[];
} {
  if (stepIndex === STEP.turnPage) {
    return { strict: ['[data-testid="left-pane"]', ...DOCKED_TOOL_PANELS], yielding: [] };
  }
  if (stepIndex === STEP.editText) {
    return { strict: TOUR_KEEP_CLEAR, yielding: [...TOUR_KEEP_CLEAR_NEAR, STEP2_PARAGRAPH] };
  }
  return { strict: TOUR_KEEP_CLEAR, yielding: TOUR_KEEP_CLEAR_NEAR };
}

export interface TourExitEffects {
  close: () => void;
  /** Confetti and the horn. */
  celebrate: () => void;
  announceDone: () => void;
}

/**
 * Leaves the tour. On the last step every way out (Finish, the close button, Escape) finishes
 * it: celebrate unless motion is reduced, close, and announce. Earlier steps only close.
 */
export function leaveTour(isLast: boolean, fx: TourExitEffects, reducedMotion: boolean): void {
  if (isLast && !reducedMotion) fx.celebrate();
  fx.close();
  if (isLast) fx.announceDone();
}

const VIEW_ORDER: readonly CanvasViewMode[] = ['edit', 'spread', 'imposed'];

const VIEW_LABELS: Record<CanvasViewMode, MessageKey> = {
  edit: 'topbar.viewEdit',
  spread: 'topbar.viewSpread',
  imposed: 'topbar.viewImposed',
};

/** Facts the tour reads from the DOM when layout changes. */
export interface DomFlags {
  /** A modal dialog is open (the card then rings and points at its exit button). */
  dialogOpen: boolean;
  renameDialogOpen: boolean;
}

export const NO_DOM_FLAGS: DomFlags = {
  dialogOpen: false,
  renameDialogOpen: false,
};

export function sameFlags(a: DomFlags, b: DomFlags): boolean {
  return a.dialogOpen === b.dialogOpen && a.renameDialogOpen === b.renameDialogOpen;
}

export interface StepFlags extends DomFlags {
  markerRemoved: boolean;
  sawImages: boolean;
  sawSignaturesMap: boolean;
  sawInspector: boolean;
  /** Canvas views shown while the views step was showing, this run. */
  seenViews: ReadonlySet<CanvasViewMode>;
  /** True on coarse touch pointers so tour hints use touch wording instead of mouse/keyboard shortcuts. */
  coarsePointer?: boolean;
  /** True on portrait phone where ribbon commands live inside a tab sheet (`ribbonSheetOpen`). */
  phoneLayout?: boolean;
}

/** Subset of StudioStore fields needed to resolve tour steps and focus context. */
export type TourStudioSlice = Pick<
  StudioStore,
  | 'structure'
  | 'isPdfProject'
  | 'previewSpreadPage'
  | 'activeSpreadPage'
  | 'smartTypographyCount'
  | 'canvasView'
  | 'leftPaneOpen'
  | 'rightToolPanel'
  | 'ribbonTab'
  | 'ribbonSheetOpen'
  | 'renamedNodeCount'
  | 'selectedNodeId'
  | 'compileState'
  | 'diagnostics'
  | 'activeModal'
  | 'sawBookOptions'
  | 'inspectorOpen'
  | 'imposedOutput'
  | 'sawImposeOptions'
  | 'exportedArchiveCount'
  | 'sawCommandPaletteSearch'
  | 'switchCanvasView'
  | 'setRibbonTab'
  | 'setCanvasView'
>;

function draftChapterId(studio: Pick<StudioStore, 'structure'>): number | null {
  const tree = studio.structure?.tree ?? [];
  const found = tree.find((n) => /\(draft\)/i.test(n.title));
  return found?.id ?? tree[tree.length - 1]?.id ?? null;
}

export function firstChapterId(studio: Pick<StudioStore, 'structure'>): number | null {
  return studio.structure?.volumes[0]?.first_node ?? studio.structure?.tree[0]?.id ?? null;
}

/** Switches tabs/views when revisiting a step via Back so its highlighted control is visible. */
export function focusStepContext(
  stepIndex: number,
  studio: Pick<StudioStore, 'switchCanvasView' | 'setRibbonTab' | 'setCanvasView'>,
  markerRemoved: boolean,
): void {
  switch (stepIndex) {
    case STEP.turnPage:
      studio.switchCanvasView('spread');
      break;
    case STEP.editText:
      studio.setRibbonTab('edit');
      if (!markerRemoved) studio.setCanvasView('edit');
      break;
    case STEP.structure:
      studio.setRibbonTab('structure');
      break;
    case STEP.typeset:
      studio.setRibbonTab('typeset');
      break;
    case STEP.images:
      studio.setRibbonTab('edit');
      break;
    case STEP.impose:
      studio.setRibbonTab('impose');
      break;
    case STEP.save:
      studio.setRibbonTab('file');
      break;
    default:
      break;
  }
}

export function resolveStep(
  stepIndex: number,
  studio: TourStudioSlice,
  flags: StepFlags,
): ResolvedStep {
  const tabOpen = (tab: TourStudioSlice['ribbonTab']) =>
    studio.ribbonTab === tab && (!flags.phoneLayout || studio.ribbonSheetOpen);

  switch (stepIndex) {
    case STEP.turnPage: {
      const turned = studio.previewSpreadPage > 1 || studio.activeSpreadPage > 1;
      return {
        title: 'tour.step1.title',
        body: flags.coarsePointer ? 'tour.step1.bodyTouch' : 'tour.step1.body',
        selectors: ['[data-testid="btn-next-spread"]', '[data-testid="btn-prev-spread"]'],
        done: turned,
        autoAdvance: true,
      };
    }

    case STEP.editText: {
      const removed = flags.markerRemoved;
      const curled = studio.smartTypographyCount > 0;
      const inEdit = studio.canvasView === 'edit';

      let body: MessageKey = 'tour.step2.bodySwitch';
      let selectors: string[] = ['[data-testid="view-mode-edit"]'];
      if (inEdit && !removed) {
        body = 'tour.step2.bodyEdit';
        selectors = [
          '[data-testid^="save-block-"]:not([aria-disabled="true"]):not(:disabled)',
          '[data-testid^="block-card-"]',
        ];
      } else if (removed) {
        body = 'tour.step2.bodyQuotes';
        selectors =
          !curled && studio.rightToolPanel === 'smart'
            ? ['[data-testid="btn-smart-apply"]']
            : tabOpen('edit')
              ? ['[data-testid="ribbon-smart-typography"]']
              : ['[data-testid="ribbon-tab-edit"]'];
      }

      return {
        title: 'tour.step2.title',
        body,
        selectors,
        checks: [
          { label: 'tour.step2.checkRemove', done: removed },
          { label: 'tour.step2.checkQuotes', done: curled },
        ],
        done: removed && curled,
        autoAdvance: true,
      };
    }

    case STEP.structure: {
      const hasDraft = (studio.structure?.tree ?? []).some((n) => /\(draft\)/i.test(n.title));
      const renamed = !hasDraft || studio.renamedNodeCount > 0;
      const draftId = draftChapterId(studio);
      const onStructure = tabOpen('structure');
      const draftSelected = draftId !== null && studio.selectedNodeId === draftId;

      let body: MessageKey = 'tour.step3.bodyTab';
      let selectors: string[] = ['[data-testid="ribbon-tab-structure"]'];
      if (renamed) {
        body = 'tour.step3.bodyDone';
        selectors = onStructure
          ? ['[data-testid="ribbon-rename-node"]']
          : ['[data-testid="ribbon-tab-structure"]'];
      } else if (flags.renameDialogOpen) {
        body = 'tour.step3.bodyDialogOpen';
        selectors = [];
      } else if (onStructure && !draftSelected && draftId !== null && !studio.leftPaneOpen) {
        body = 'tour.step3.bodyOpenPane';
        selectors = ['[data-testid="toggle-left-pane"]'];
      } else if (onStructure && !draftSelected && draftId !== null) {
        body = 'tour.step3.bodySelect';
        selectors = [`[data-testid="tree-node-${draftId}"]`];
      } else if (onStructure) {
        body = 'tour.step3.bodyRename';
        selectors = ['[data-testid="ribbon-rename-node"]'];
      }

      return { title: 'tour.step3.title', body, selectors, done: renamed, autoAdvance: true };
    }

    case STEP.typeset: {
      const compiled = studio.compileState === 'ready' && studio.diagnostics !== null;
      const onTypeset = tabOpen('typeset');

      let body: MessageKey = 'tour.step4.bodyTab';
      let selectors: string[] = ['[data-testid="ribbon-tab-typeset"]'];
      if (studio.activeModal?.kind === 'bookOptions') {
        body = 'tour.step4.bodyOptionsOpen';
        selectors = [];
      } else if (onTypeset && !studio.sawBookOptions) {
        body = 'tour.step4.bodyOptions';
        selectors = ['[data-testid="btn-more-typeset-options"]'];
      } else if (onTypeset) {
        body = 'tour.step4.bodyCompile';
        selectors = ['[data-testid="ribbon-compile-book"]'];
      }

      return {
        title: 'tour.step4.title',
        body,
        selectors,
        checks: [
          { label: 'tour.step4.checkOptions', done: studio.sawBookOptions },
          { label: 'tour.step4.checkCompile', done: compiled },
        ],
        done: studio.sawBookOptions && compiled && studio.activeModal?.kind !== 'bookOptions',
        autoAdvance: true,
      };
    }

    case STEP.images: {
      const modalOpen = studio.activeModal?.kind === 'images';
      const onEdit = tabOpen('edit');
      return {
        title: 'tour.step6.title',
        body: modalOpen ? 'tour.step6.bodyOpen' : onEdit ? 'tour.step6.body' : 'tour.step6.bodyTab',
        selectors: modalOpen
          ? []
          : onEdit
            ? ['[data-testid="ribbon-open-images"]']
            : ['[data-testid="ribbon-tab-edit"]'],
        done: flags.sawImages && !modalOpen,
        autoAdvance: true,
      };
    }

    case STEP.impose: {
      const imposed = studio.imposedOutput !== null;
      const onImpose = tabOpen('impose');
      const optionsOpen = studio.activeModal?.kind === 'imposeOptions';
      const mapOpen = studio.activeModal?.kind === 'signatures';
      const tab = '[data-testid="ribbon-tab-impose"]';

      let body: MessageKey = onImpose ? 'tour.step7.body' : 'tour.step7.bodyTab';
      let selectors = onImpose
        ? ['[data-testid="ribbon-impose-view"]', '[data-testid="btn-impose-from-canvas"]']
        : [tab];
      if (optionsOpen) {
        body = 'tour.step7.bodyOptionsOpen';
        selectors = [];
      } else if (mapOpen) {
        body = 'tour.step7.bodyMapOpen';
        selectors = [];
      } else if (imposed && !studio.sawImposeOptions) {
        body = 'tour.step7.bodyOptions';
        selectors = onImpose ? ['[data-testid="ribbon-impose-options"]'] : [tab];
      } else if (imposed) {
        body = 'tour.step7.bodyDone';
        selectors = [
          onImpose ? '[data-testid="ribbon-signatures-map"]' : tab,
          '[data-testid="status-open-signatures-map"]',
        ];
      }

      return {
        title: 'tour.step7.title',
        body,
        selectors,
        checks: [
          { label: 'tour.step7.checkImpose', done: imposed },
          { label: 'tour.step7.checkOptions', done: studio.sawImposeOptions },
          { label: 'tour.step7.checkMap', done: flags.sawSignaturesMap },
        ],
        done:
          imposed &&
          studio.sawImposeOptions &&
          !optionsOpen &&
          flags.sawSignaturesMap &&
          !mapOpen,
        autoAdvance: true,
      };
    }

    case STEP.views: {
      const nextView = VIEW_ORDER.find((v) => !flags.seenViews.has(v));
      return {
        title: 'tour.stepViews.title',
        body: 'tour.stepViews.body',
        selectors: nextView
          ? [`[data-testid="view-mode-${nextView}"]`]
          : ['[data-testid="canvas-view-switch"]'],
        checks: VIEW_ORDER.map((v) => ({ label: VIEW_LABELS[v], done: flags.seenViews.has(v) })),
        done: nextView === undefined,
        autoAdvance: true,
      };
    }

    case STEP.statusAndHealth: {
      const open = studio.inspectorOpen;
      return {
        title: 'tour.stepStatus.title',
        body: open ? 'tour.stepStatus.bodyOpen' : 'tour.stepStatus.body',
        selectors: open
          ? ['[data-testid="craft-inspector-close"]', '[data-testid="status-inspector-toggle"]']
          : ['[data-testid="status-inspector-toggle"]'],
        infoSelector: open || flags.sawInspector ? undefined : '[data-testid="status-telemetry"]',
        done: flags.sawInspector && !open,
        autoAdvance: true,
      };
    }

    case STEP.save: {
      const onFile = tabOpen('file');
      return {
        title: 'tour.step8.title',
        body: onFile ? 'tour.step8.body' : 'tour.step8.bodyTab',
        selectors: onFile
          ? ['[data-testid="ribbon-export-archive"]']
          : ['[data-testid="ribbon-tab-file"]'],
        done: studio.exportedArchiveCount > 0,
        autoAdvance: true,
      };
    }

    default: {
      const searched = studio.sawCommandPaletteSearch;
      const paletteOpen = studio.activeModal?.kind === 'commandPalette';
      return {
        title: 'tour.step9.title',
        body: searched
          ? flags.coarsePointer
            ? 'tour.step9.bodyDoneTouch'
            : 'tour.step9.bodyDone'
          : paletteOpen
            ? 'tour.step9.bodyOpen'
            : flags.coarsePointer
              ? 'tour.step9.bodyTouch'
              : 'tour.step9.body',
        selectors: searched
          ? []
          : paletteOpen
            ? ['[data-testid="command-palette-input"]']
            : ['[data-testid="btn-command-palette"]'],
        done: searched,
      };
    }
  }
}
