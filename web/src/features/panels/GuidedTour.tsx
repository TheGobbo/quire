import { ArrowLeft, Check, GraduationCap, X } from '@/ui/icons';
import {
  type Dispatch,
  type ReactNode,
  type RefObject,
  type SetStateAction,
  useEffect,
  useRef,
  useState,
} from 'react';
import { createPortal } from 'react-dom';
import { type MessageKey, useI18n } from '@/i18n';
import { type CanvasViewMode, TUTORIAL_STEP_COUNT, useStudio } from '@/state/studioStore';
import { dialogExitButton, QBadge, QButton, QDialog, useTopLayer } from '@/ui';
import styles from '@/components/studio.module.css';

type Studio = ReturnType<typeof useStudio>;

/** Step indexes, in tour order. TUTORIAL_STEP_COUNT in the store must match the length. */
const STEP = {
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
const DIALOG_BODIES: ReadonlySet<MessageKey> = new Set<MessageKey>([
  'tour.step3.bodyDialogOpen',
  'tour.step4.bodyOptionsOpen',
  'tour.step6.bodyOpen',
  'tour.step7.bodyMapOpen',
]);

/** How long a just-completed step stays still, with its ticks drawn, before the tour moves on. */
const CELEBRATE_MS = 1100;

interface ResolvedStep {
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
const VIEW_ORDER: readonly CanvasViewMode[] = ['spread', 'imposed', 'edit'];

interface StepFlags extends DomFlags {
  markerRemoved: boolean;
  sawImages: boolean;
  sawSignaturesMap: boolean;
  /** Canvas views shown while the views step was showing, this run. */
  seenViews: ReadonlySet<CanvasViewMode>;
}

/** Facts the tour reads from the DOM each frame. */
interface DomFlags {
  /** A modal dialog is open (the card then rings and points at its exit button). */
  dialogOpen: boolean;
  renameDialogOpen: boolean;
}

const NO_DOM_FLAGS: DomFlags = {
  dialogOpen: false,
  renameDialogOpen: false,
};

function sameFlags(a: DomFlags, b: DomFlags): boolean {
  return a.dialogOpen === b.dialogOpen && a.renameDialogOpen === b.renameDialogOpen;
}

function draftChapterId(studio: Studio): number | null {
  const tree = studio.structure?.tree ?? [];
  const found = tree.find((n) => /\(draft\)/i.test(n.title));
  return found?.id ?? tree[tree.length - 1]?.id ?? null;
}

function firstChapterId(studio: Studio): number | null {
  return studio.structure?.volumes[0]?.first_node ?? studio.structure?.tree[0]?.id ?? null;
}

/** Switches tabs/views when revisiting a step via Back so its highlighted control is visible. */
function focusStepContext(stepIndex: number, studio: Studio, markerRemoved: boolean): void {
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

function resolveStep(stepIndex: number, studio: Studio, flags: StepFlags): ResolvedStep {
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

interface Box {
  top: number;
  left: number;
  width: number;
  height: number;
}

type Placement = 'below' | 'above' | 'right' | 'left' | 'corner';

interface Layout {
  ring: Box | null;
  card: { top: number; left: number };
  placement: Placement;
  arrow: number;
  /** Docked beside or inside an open dialog, clear of its header and footer. */
  docked: boolean;
}

interface DialogBounds {
  rect: DOMRect;
  /** Bottom edge of the dialog header: the card never goes above this line. */
  headerBottom: number;
  /** Top edge of the dialog footer (or the dialog bottom when it has none). */
  footerTop: number;
  /** The button that leaves the dialog (Save, Close...), if it has one on screen. */
  exit: DOMRect | null;
}

const GAP = 14;
const MARGIN = 14;
const RING_PAD = 4;

function sameLayout(a: Layout | null, b: Layout): boolean {
  return (
    a !== null &&
    a.placement === b.placement &&
    a.arrow === b.arrow &&
    a.docked === b.docked &&
    a.card.top === b.card.top &&
    a.card.left === b.card.left &&
    JSON.stringify(a.ring) === JSON.stringify(b.ring)
  );
}

function ringAround(target: DOMRect): Box {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const left = Math.max(2, target.left - RING_PAD);
  const top = Math.max(2, target.top - RING_PAD);
  return {
    top: Math.round(top),
    left: Math.round(left),
    width: Math.round(Math.min(vw - 2, target.right + RING_PAD) - left),
    height: Math.round(Math.min(vh - 2, target.bottom + RING_PAD) - top),
  };
}

/**
 * With a dialog open the card rings that dialog's exit button and points at it: beside the
 * dialog when there is side room, else below it, else inside it just above the footer. The
 * card never covers the dialog's title bar.
 */
function dockToDialog(dialog: DialogBounds, cardW: number, cardH: number): Layout {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const { rect, exit } = dialog;
  const ring = exit ? ringAround(exit) : null;
  // Without an exit to point at, aim at the dialog's bottom-right corner.
  const cx = exit ? exit.left + exit.width / 2 : rect.right - 16 - cardW / 2;
  const cy = exit ? exit.top + exit.height / 2 : rect.bottom - cardH / 2;
  const clampX = (x: number) => Math.round(Math.min(Math.max(MARGIN, x), vw - cardW - MARGIN));
  const clampY = (y: number) => Math.round(Math.min(Math.max(MARGIN, y), vh - cardH - MARGIN));
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), cardW - 20));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), cardH - 20));
  const docked = (top: number, left: number, placement: Placement, arrow: number): Layout => ({
    ring,
    card: { top: Math.round(top), left: Math.round(left) },
    placement: ring ? placement : 'corner',
    arrow: ring ? arrow : 0,
    docked: true,
  });

  const sideTop = clampY(cy - cardH / 2);
  if (vw - rect.right >= cardW + GAP + MARGIN) {
    return docked(sideTop, rect.right + GAP, 'right', arrowY(sideTop));
  }
  if (rect.left >= cardW + GAP + MARGIN) {
    return docked(sideTop, rect.left - GAP - cardW, 'left', arrowY(sideTop));
  }
  // The header's dismiss button: sit inside, just under the title bar, pointing up at it.
  if (exit && exit.bottom <= dialog.headerBottom + 1) {
    const left = clampX(Math.min(cx + 24 - cardW, rect.right - 12 - cardW));
    return docked(dialog.headerBottom + 8, left, 'below', arrowX(left));
  }
  if (vh - rect.bottom >= cardH + GAP + MARGIN) {
    const left = clampX(cx - cardW / 2);
    return docked(rect.bottom + GAP, left, 'below', arrowX(left));
  }
  const top = Math.max(dialog.headerBottom + 12, dialog.footerTop - GAP - cardH);
  const left = clampX(Math.min(cx + 24 - cardW, rect.right - 16 - cardW));
  return docked(top, left, 'above', arrowX(left));
}

/** Places the callout beside the highlighted control while staying off dialogs, side rails, and the central canvas. */
function computeLayout(
  target: DOMRect | null,
  cardW: number,
  cardH: number,
  dialog: DialogBounds | null,
  rightPanelRect: DOMRect | null,
): Layout {
  if (dialog) return dockToDialog(dialog, cardW, cardH);

  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const maxRight = rightPanelRect ? Math.max(cardW + MARGIN * 2, rightPanelRect.left - GAP) : vw - MARGIN;
  const clampX = (x: number) =>
    Math.round(Math.min(Math.max(MARGIN, x), Math.max(MARGIN, maxRight - cardW)));
  const clampY = (y: number) => Math.round(Math.min(Math.max(MARGIN, y), vh - cardH - MARGIN));

  if (!target) {
    return {
      ring: null,
      card: { top: clampY(vh - cardH - 38), left: clampX(maxRight - cardW) },
      placement: 'corner',
      arrow: 0,
      docked: false,
    };
  }

  const ring = ringAround(target);

  // Wide manuscript blocks: sit in the margin to their left (over the sidebar), level with the
  // block's top, so the text stays clear and the toast corner stays free.
  if (target.width > 420 && target.height > 120) {
    if (target.left - GAP - cardW - MARGIN >= 0) {
      const top = clampY(target.top);
      return {
        ring,
        card: { top, left: Math.round(target.left - GAP - cardW) },
        placement: 'left',
        arrow: Math.round(Math.min(Math.max(20, target.top + 28 - top), cardH - 20)),
        docked: false,
      };
    }
    return {
      ring,
      card: { top: clampY(vh - cardH - 42), left: MARGIN },
      placement: 'corner',
      arrow: 0,
      docked: false,
    };
  }

  // Target inside a right-side tool panel: sit to its left so the diff cards stay clickable.
  if (rightPanelRect && target.left >= rightPanelRect.left - 12) {
    const left = Math.round(Math.max(MARGIN, rightPanelRect.left - GAP - cardW));
    const top = clampY(target.top + target.height / 2 - cardH / 2);
    return {
      ring,
      card: { top, left },
      placement: 'left',
      arrow: Math.round(Math.min(Math.max(20, target.top + target.height / 2 - top), cardH - 20)),
      docked: false,
    };
  }

  const cx = target.left + target.width / 2;
  const cy = target.top + target.height / 2;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), cardW - 20));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), cardH - 20));
  const above = (): Layout => {
    const left = clampX(cx - cardW / 2);
    return { ring, card: { top: Math.round(target.top - GAP - cardH), left }, placement: 'above', arrow: arrowX(left), docked: false };
  };

  const fitsAbove = target.top - GAP - cardH - MARGIN >= 0;
  if (cy > vh * 0.55 && fitsAbove) return above();
  if (target.bottom + GAP + cardH + MARGIN <= vh) {
    const left = clampX(cx - cardW / 2);
    return { ring, card: { top: Math.round(target.bottom + GAP), left }, placement: 'below', arrow: arrowX(left), docked: false };
  }
  if (fitsAbove) return above();
  if (target.right + GAP + cardW <= maxRight) {
    const top = clampY(cy - cardH / 2);
    return { ring, card: { top, left: Math.round(target.right + GAP) }, placement: 'right', arrow: arrowY(top), docked: false };
  }
  if (target.left - GAP - cardW - MARGIN >= 0) {
    const top = clampY(cy - cardH / 2);
    return { ring, card: { top, left: Math.round(target.left - GAP - cardW) }, placement: 'left', arrow: arrowY(top), docked: false };
  }
  return {
    ring,
    card: { top: clampY(vh - cardH - 38), left: MARGIN },
    placement: 'corner',
    arrow: 0,
    docked: false,
  };
}

/** The topmost visible modal dialog, with its header and footer edges. */
function openDialogBounds(): DialogBounds | null {
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"], [role="alertdialog"]');
  for (let i = dialogs.length - 1; i >= 0; i -= 1) {
    const el = dialogs[i];
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;
    const header = el.firstElementChild?.getBoundingClientRect();
    const footer = el.children.length >= 3 ? el.lastElementChild?.getBoundingClientRect() : undefined;
    const exit = dialogExitButton(el)?.getBoundingClientRect();
    return {
      rect,
      headerBottom: header ? header.bottom : rect.top,
      footerTop: footer ? footer.top : rect.bottom,
      exit: exit && exit.width > 0 && exit.height > 0 ? exit : null,
    };
  }
  return null;
}

/**
 * Tracks the target and open dialogs every frame, reports the DOM flags through `setFlags`,
 * and returns where the card goes. While `frozen` (a step just completed) the card and ring
 * stay exactly where they are.
 */
function useTourLayout(
  selectorsKey: string,
  cardRef: RefObject<HTMLElement | null>,
  frozen: boolean,
  setFlags: Dispatch<SetStateAction<DomFlags>>,
) {
  const [layout, setLayout] = useState<Layout | null>(null);
  // The tour closed: forget the old position so a restart measures afresh instead of flying in.
  if (!selectorsKey && layout !== null) setLayout(null);

  useEffect(() => {
    if (!selectorsKey || frozen) return;
    const selectors = selectorsKey.split('\n').filter(Boolean);
    let frame = 0;
    let last: Layout | null = null;
    let lastFlags: DomFlags | null = null;
    const tick = () => {
      let rect: DOMRect | null = null;
      for (const sel of selectors) {
        const r = document.querySelector(sel)?.getBoundingClientRect();
        if (r && r.width > 0 && r.height > 0) {
          rect = r;
          break;
        }
      }
      const card = cardRef.current;
      const dialog = openDialogBounds();
      const rightPanelRect =
        document
          .querySelector('[data-testid="smart-typography-dialog"], [data-testid="find-replace-dialog"]')
          ?.getBoundingClientRect() ?? null;
      const flags: DomFlags = {
        dialogOpen: dialog !== null,
        renameDialogOpen: Boolean(document.querySelector('[data-testid="rename-node-dialog"]')),
      };
      if (!lastFlags || !sameFlags(lastFlags, flags)) {
        lastFlags = flags;
        setFlags((prev) => (sameFlags(prev, flags) ? prev : flags));
      }
      const next = computeLayout(
        rect,
        card?.offsetWidth ?? 344,
        card?.offsetHeight ?? 160,
        dialog,
        rightPanelRect && rightPanelRect.width > 0 ? rightPanelRect : null,
      );
      if (!sameLayout(last, next)) {
        last = next;
        setLayout(next);
      }
      frame = window.requestAnimationFrame(tick);
    };
    frame = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frame);
  }, [selectorsKey, cardRef, frozen, setFlags]);
  return layout;
}

/**
 * Guided Tour: promotes into the browser's Top Layer above modal backdrops (never blurred),
 * rings only the exact control for the current step, and, while a dialog is open, rings and
 * points at that dialog's exit button from beside it, never over its title bar.
 * A step that the user completes while it is showing ticks off, holds still for a moment,
 * then moves on once; a step that was already complete on arrival never auto-advances.
 */
export function GuidedTour() {
  const { t } = useI18n();
  const studio = useStudio();
  const {
    tourStep,
    tourRunId,
    setTourStep,
    pushToast,
    activeChapter,
    imagesModalOpen,
    signaturesDialogOpen,
    canvasView,
    inspectorOpen,
    setInspectorTab,
    diagnostics,
  } = studio;
  const active = tourStep !== null && Boolean(studio.structure) && !studio.isPdfProject;
  const stepIndex = Math.min(tourStep ?? 0, TUTORIAL_STEP_COUNT - 1);
  const isLast = stepIndex >= TUTORIAL_STEP_COUNT - 1;
  const layerRef = useRef<HTMLDivElement | null>(null);
  const cardRef = useRef<HTMLElement | null>(null);
  useTopLayer(layerRef, active, 1);

  const firstId = firstChapterId(studio);
  const firstBlockText =
    activeChapter && firstId !== null && activeChapter.node_id === firstId
      ? (activeChapter.blocks[0]?.text ?? null)
      : null;

  const [sawImages, setSawImages] = useState(false);
  const [sawSignaturesMap, setSawSignaturesMap] = useState(false);
  const [seenViews, setSeenViews] = useState<ReadonlySet<CanvasViewMode>>(() => new Set());
  const [markerRemoved, setMarkerRemoved] = useState(false);

  useEffect(() => {
    const id = window.setTimeout(() => {
      setSawImages(false);
      setSawSignaturesMap(false);
      setSeenViews(new Set());
      setMarkerRemoved(false);
    }, 0);
    return () => window.clearTimeout(id);
  }, [tourRunId]);

  useEffect(() => {
    if (!active || firstBlockText === null) return;
    const removed = !firstBlockText.includes('REMOVE ME');
    if (removed !== markerRemoved) {
      const id = window.setTimeout(() => setMarkerRemoved(removed), 0);
      return () => window.clearTimeout(id);
    }
  }, [active, firstBlockText, markerRemoved]);

  useEffect(() => {
    if (active && stepIndex === STEP.images && imagesModalOpen && !sawImages) {
      const id = window.setTimeout(() => setSawImages(true), 0);
      return () => window.clearTimeout(id);
    }
  }, [active, stepIndex, imagesModalOpen, sawImages]);

  useEffect(() => {
    if (active && stepIndex === STEP.impose && signaturesDialogOpen && !sawSignaturesMap) {
      const id = window.setTimeout(() => setSawSignaturesMap(true), 0);
      return () => window.clearTimeout(id);
    }
  }, [active, stepIndex, signaturesDialogOpen, sawSignaturesMap]);

  useEffect(() => {
    if (active && stepIndex === STEP.views && !seenViews.has(canvasView)) {
      const id = window.setTimeout(
        () => setSeenViews((prev) => new Set(prev).add(canvasView)),
        0,
      );
      return () => window.clearTimeout(id);
    }
  }, [active, stepIndex, canvasView, seenViews]);

  useEffect(() => {
    if (
      active &&
      stepIndex === STEP.inspector &&
      inspectorOpen &&
      (diagnostics?.image_warnings.length ?? 0) > 0
    ) {
      setInspectorTab('images');
    }
  }, [active, stepIndex, inspectorOpen, diagnostics?.image_warnings.length, setInspectorTab]);

  // DOM flags come from the layout loop's previous frame; `done` never depends on them.
  const [domFlags, setDomFlags] = useState<DomFlags>(NO_DOM_FLAGS);
  const resolved = resolveStep(stepIndex, studio, {
    markerRemoved,
    sawImages,
    sawSignaturesMap,
    seenViews,
    ...domFlags,
  });

  // Remember, per run and step, whether the step was still open on arrival. Only those may auto-advance.
  const arrivalKey = active ? `${tourRunId}:${stepIndex}` : '';
  const [arrival, setArrival] = useState<{ key: string; armed: boolean } | null>(null);
  if (arrivalKey && arrival?.key !== arrivalKey) {
    setArrival({ key: arrivalKey, armed: !resolved.done });
  } else if (!arrivalKey && arrival !== null) {
    setArrival(null);
  }
  const celebrating =
    active &&
    !isLast &&
    arrival?.key === arrivalKey &&
    arrival.armed &&
    resolved.done &&
    Boolean(resolved.autoAdvance);

  const selectorsKey = active ? resolved.selectors.join('\n') || '__corner__' : '';
  const layout = useTourLayout(selectorsKey, cardRef, celebrating, setDomFlags);
  const body: MessageKey =
    domFlags.dialogOpen && !DIALOG_BODIES.has(resolved.body) && !celebrating
      ? 'tour.dialogOpen'
      : resolved.body;

  useEffect(() => {
    if (!celebrating) return;
    const id = window.setTimeout(() => setTourStep(stepIndex + 1), CELEBRATE_MS);
    return () => window.clearTimeout(id);
  }, [celebrating, stepIndex, setTourStep]);

  // The first placement appears in place; only later moves glide.
  const [settled, setSettled] = useState(false);
  if (!layout && settled) setSettled(false);
  useEffect(() => {
    if (!layout || settled) return;
    const id = window.requestAnimationFrame(() => setSettled(true));
    return () => window.cancelAnimationFrame(id);
  }, [layout, settled]);

  useEffect(() => {
    if (!active) return;
    // Capture phase, so an open dialog is seen BEFORE its own Escape handler unmounts it:
    // Escape closes only the open dialog, never the tour.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      const openListbox = Array.from(document.querySelectorAll<HTMLElement>('[role="listbox"]')).some(
        (el) => el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0,
      );
      if (openListbox) return;
      setTourStep(null);
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [active, setTourStep]);

  if (!active || tourStep === null || typeof document === 'undefined') return null;
  const ring = celebrating ? null : (layout?.ring ?? null);

  return createPortal(
    <div ref={layerRef} className={styles.tourLayer} data-q-persistent-overlay="">
      {ring && (
        <div
          className={styles.tourBeacon}
          style={{ top: ring.top, left: ring.left, width: ring.width, height: ring.height }}
          data-testid="tour-beacon"
          aria-hidden="true"
        />
      )}
      <section
        ref={cardRef}
        className={styles.tourCard}
        data-placement={layout?.placement ?? 'corner'}
        data-docked={layout?.docked ? 'true' : undefined}
        data-placed={layout ? 'true' : undefined}
        data-settled={settled ? 'true' : undefined}
        data-celebrating={celebrating ? 'true' : undefined}
        style={{
          top: layout?.card.top ?? 0,
          left: layout?.card.left ?? 0,
          ['--tour-arrow' as string]: `${layout?.arrow ?? 0}px`,
        }}
        aria-label={t('tour.label')}
        aria-live="polite"
        data-testid="tour-bar"
        data-quire-tour-step={stepIndex + 1}
      >
        <div className={styles.tourCardHead}>
          <span className={styles.tourEyebrow}>
            <GraduationCap size={14} aria-hidden="true" />
            {t('tour.stepOf', { step: stepIndex + 1, total: TUTORIAL_STEP_COUNT })}
          </span>
          <span className={styles.tourDots} aria-hidden="true">
            {Array.from({ length: TUTORIAL_STEP_COUNT }, (_, i) => (
              <span
                key={i}
                className={`${styles.tourDot} ${
                  i < stepIndex || (i === stepIndex && celebrating)
                    ? styles.tourDotDone
                    : i === stepIndex
                      ? styles.tourDotCurrent
                      : ''
                }`}
              />
            ))}
          </span>
          {resolved.done && !resolved.informational && (
            <QBadge tone="ok" className={styles.tourDoneBadge} testId="tour-done-badge">
              <Check size={11} strokeWidth={3} aria-hidden="true" />
              {t('tour.doneBadge')}
            </QBadge>
          )}
          <QButton
            variant="ghost"
            size="xs"
            icon={<X />}
            ariaLabel={t('tour.exit')}
            title={t('tour.exit')}
            testId="tour-exit"
            className={styles.tourClose}
            onClick={() => setTourStep(null)}
          />
        </div>

        <h2 className={styles.tourTitle} data-testid="tour-title">
          {t(resolved.title)}
        </h2>
        <p className={styles.tourBody} data-testid="tour-body">
          {t(body)}
        </p>

        {resolved.checks && (
          <ul className={styles.tourChecklist}>
            {resolved.checks.map((c) => (
              <li key={c.label} className={c.done ? styles.tourCheckDone : undefined}>
                <span className={styles.tourCheckBox} aria-hidden="true">
                  {c.done && <Check size={11} strokeWidth={3} />}
                </span>
                <span>{t(c.label)}</span>
              </li>
            ))}
          </ul>
        )}

        <div className={styles.tourNav}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ArrowLeft />}
            disabled={stepIndex === 0}
            testId="tour-prev"
            onClick={() => {
              const prevStep = stepIndex - 1;
              focusStepContext(prevStep, studio, markerRemoved);
              setTourStep(prevStep);
            }}
          >
            {t('tour.prev')}
          </QButton>
          <QButton
            variant={resolved.done ? 'primary' : 'secondary'}
            size="xs"
            testId="tour-next"
            onClick={() => {
              if (isLast) {
                setTourStep(null);
                pushToast('ok', t('tour.done'));
              } else {
                setTourStep(stepIndex + 1);
              }
            }}
          >
            {isLast ? t('tour.finish') : t('tour.next')}
          </QButton>
        </div>
      </section>
    </div>,
    document.body,
  );
}

/** Confirms replacing the open book with the tutorial book. */
export function TutorialConfirmDialog(): ReactNode {
  const { t } = useI18n();
  const { tutorialConfirmOpen, setTutorialConfirmOpen, startTutorial } = useStudio();
  return (
    <QDialog
      open={tutorialConfirmOpen}
      onOpenChange={setTutorialConfirmOpen}
      title={t('tour.confirmTitle')}
      size="sm"
      testId="tutorial-confirm-dialog"
      footer={
        <>
          <QButton variant="secondary" onClick={() => setTutorialConfirmOpen(false)}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            icon={<GraduationCap />}
            testId="confirm-open-tutorial"
            onClick={() => void startTutorial()}
          >
            {t('tour.confirmOpen')}
          </QButton>
        </>
      }
    >
      <p style={{ margin: 0, fontSize: 'var(--q-text-md)', color: 'var(--q-ink-secondary)' }}>
        {t('tour.confirmBody')}
      </p>
    </QDialog>
  );
}
