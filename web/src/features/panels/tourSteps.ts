import type { MessageKey } from '@/i18n';
import type { CanvasViewMode, StudioStore } from '@/state/studioStore';

/** Step indexes, in tour order. TUTORIAL_STEP_COUNT in the store must match the length. */
export const STEP = {
  turnPage: 0,
  views: 1,
  editText: 2,
  structure: 3,
  typeset: 4,
  statusBar: 5,
  inspector: 6,
  images: 7,
  impose: 8,
  save: 9,
  quickFind: 10,
} as const;

const STEP_TITLES: Record<keyof typeof STEP, MessageKey> = {
  turnPage: 'tour.step1.title',
  views: 'tour.stepViews.title',
  editText: 'tour.step2.title',
  structure: 'tour.step3.title',
  typeset: 'tour.step4.title',
  statusBar: 'tour.stepStatus.title',
  inspector: 'tour.step5.title',
  images: 'tour.step6.title',
  impose: 'tour.step7.title',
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
  'tour.step3.bodyDialogOpen',
  'tour.step4.bodyOptionsOpen',
  'tour.step6.bodyOpen',
  'tour.step7.bodyMapOpen',
]);

/** How long a just-completed step stays still, with its ticks drawn, before the tour moves on. */
export const CELEBRATE_MS = 1100;

export interface ResolvedStep {
  title: MessageKey;
  body: MessageKey;
  /** CSS selector(s) for the exact clickable control to ring (first visible wins). */
  selectors: string[];
  /** Optional compact checklist for multi-part steps. */
  checks?: Array<{ label: MessageKey; done: boolean }>;
  /** True when the user has completed this step through the real UI. */
  done: boolean;
  /** Read-only step: nothing to do, so no "Done" badge. */
  informational?: boolean;
  /** Move on once when the step goes from not-done to done while it is showing. */
  autoAdvance?: boolean;
}

/** The canvas views in the order the views step rings them: it ends on Text, where the next step starts. */
export const VIEW_ORDER: readonly CanvasViewMode[] = ['spread', 'imposed', 'edit'];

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
  /** Canvas views shown while the views step was showing, this run. */
  seenViews: ReadonlySet<CanvasViewMode>;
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
  | 'rightToolPanel'
  | 'ribbonTab'
  | 'renamedNodeCount'
  | 'selectedNodeId'
  | 'compileState'
  | 'diagnostics'
  | 'bookOptionsOpen'
  | 'sawBookOptions'
  | 'inspectorOpen'
  | 'imagesModalOpen'
  | 'imposedOutput'
  | 'signaturesDialogOpen'
  | 'exportedArchiveCount'
  | 'switchCanvasView'
  | 'setRibbonTab'
  | 'setCanvasView'
>;

export function draftChapterId(studio: Pick<StudioStore, 'structure'>): number | null {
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
  switch (stepIndex) {
    case STEP.turnPage: {
      const turned = studio.previewSpreadPage > 1 || studio.activeSpreadPage > 1;
      return {
        title: 'tour.step1.title',
        body: 'tour.step1.body',
        selectors: ['[data-testid="btn-next-spread"]', '[data-testid="btn-prev-spread"]'],
        done: turned,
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
        checks: [
          { label: 'topbar.viewEdit', done: flags.seenViews.has('edit') },
          { label: 'topbar.viewSpread', done: flags.seenViews.has('spread') },
          { label: 'topbar.viewImposed', done: flags.seenViews.has('imposed') },
        ],
        done: nextView === undefined,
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
        selectors = ['[data-testid^="save-block-"]', '[data-testid^="block-card-"]'];
      } else if (removed) {
        body = 'tour.step2.bodyQuotes';
        selectors =
          !curled && studio.rightToolPanel === 'smart'
            ? ['[data-testid="btn-smart-apply"]']
            : studio.ribbonTab === 'edit'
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
      const onStructure = studio.ribbonTab === 'structure';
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
      const onTypeset = studio.ribbonTab === 'typeset';

      let body: MessageKey = 'tour.step4.bodyTab';
      let selectors: string[] = ['[data-testid="ribbon-tab-typeset"]'];
      if (studio.bookOptionsOpen) {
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
        done: studio.sawBookOptions && compiled && !studio.bookOptionsOpen,
        autoAdvance: true,
      };
    }

    case STEP.statusBar:
      return {
        title: 'tour.stepStatus.title',
        body: 'tour.stepStatus.body',
        selectors: ['[data-testid="status-telemetry"]'],
        done: true,
        informational: true,
      };

    case STEP.inspector:
      return {
        title: 'tour.step5.title',
        body: 'tour.step5.body',
        selectors: ['[data-testid="status-inspector-toggle"]'],
        done: studio.inspectorOpen,
        autoAdvance: true,
      };

    case STEP.images: {
      const modalOpen = studio.imagesModalOpen;
      const onEdit = studio.ribbonTab === 'edit';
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
      const onImpose = studio.ribbonTab === 'impose';
      const mapOpen = studio.signaturesDialogOpen;
      const checks = [
        { label: 'tour.step7.checkImpose' as const, done: imposed },
        { label: 'tour.step7.checkMap' as const, done: flags.sawSignaturesMap },
      ];
      if (imposed) {
        return {
          title: 'tour.step7.title',
          body: mapOpen ? 'tour.step7.bodyMapOpen' : 'tour.step7.bodyDone',
          selectors: onImpose
            ? ['[data-testid="ribbon-signatures-map"]', '[data-testid="status-open-signatures-map"]']
            : ['[data-testid="ribbon-tab-impose"]', '[data-testid="status-open-signatures-map"]'],
          checks,
          done: flags.sawSignaturesMap && !mapOpen,
          autoAdvance: true,
        };
      }
      return {
        title: 'tour.step7.title',
        body: onImpose ? 'tour.step7.body' : 'tour.step7.bodyTab',
        selectors: onImpose
          ? ['[data-testid="ribbon-impose-view"]', '[data-testid="btn-impose-from-canvas"]']
          : ['[data-testid="ribbon-tab-impose"]'],
        checks,
        done: false,
        autoAdvance: true,
      };
    }

    case STEP.save: {
      const onFile = studio.ribbonTab === 'file';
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

    default:
      return {
        title: 'tour.step9.title',
        body: 'tour.step9.body',
        selectors: ['[data-testid="btn-command-palette"]'],
        done: true,
        informational: true,
      };
  }
}
