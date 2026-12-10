import { ArrowLeft, Check, GraduationCap, X } from '@/ui/icons';
import {
  type Dispatch,
  type ReactNode,
  type RefObject,
  type SetStateAction,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { createPortal } from 'react-dom';
import { type MessageKey, useI18n } from '@/i18n';
import {
  type CanvasViewMode,
  TUTORIAL_STEP_COUNT,
  useStudioSelector,
  useStudioShallow,
} from '@/state/studioStore';
import {
  clipRectToScrollAncestors,
  dialogExitButton,
  QBadge,
  QButton,
  QDialog,
  scrollElementIntoContainer,
  useMediaQuery,
  usePhoneLayout,
  useTopLayer,
} from '@/ui';
import styles from './GuidedTour.module.css';
import {
  DEFAULT_CONFETTI_MAX_DURATION_MS,
  prefersReducedMotion,
  runConfettiCanvas,
} from './confetti';
import {
  playConfettiSound,
  preloadConfettiSound,
  primeConfettiSound,
  stopConfettiSound,
} from './confettiSound';
import {
  arrowEdge,
  type Box,
  centerLayout,
  clampLayout,
  computeLayout,
  type DialogBounds,
  needsDialogRightLane,
  type Placement,
  prefersBannerTour,
  type RectLike,
  ringAround,
  sameLayout,
  TOUR_RIGHT_LANE,
  tourCardWidth,
  type TourLayout,
  type ViewportSize,
} from './tourLayout';
import {
  CELEBRATE_MS,
  DIALOG_BODIES,
  type DomFlags,
  firstChapterId,
  focusStepContext,
  keepClearForStep,
  leaveTour,
  NO_DOM_FLAGS,
  resolveStep,
  sameFlags,
  STEP,
} from './tourSteps';

/** Topmost visible modal dialog element, or null when none is open. */
function topOpenDialog(): HTMLElement | null {
  const dialogs = document.querySelectorAll<HTMLElement>(
    '[role="dialog"]:not([data-testid="left-pane-drawer"]), [role="alertdialog"]',
  );
  for (let i = dialogs.length - 1; i >= 0; i -= 1) {
    const el = dialogs[i];
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return el;
  }
  return null;
}

/** Topmost visible modal dialog and its anchor control (step target inside it, else exit button). */
function openDialogBounds(target: Element | null): DialogBounds | null {
  const el = topOpenDialog();
  if (!el) return null;
  const rect = el.getBoundingClientRect();
  const anchorEl = target && el.contains(target) ? target : dialogExitButton(el);
  const rawAnchor = anchorEl?.getBoundingClientRect();
  const clippedAnchor =
    anchorEl && rawAnchor && rawAnchor.width > 0 && rawAnchor.height > 0
      ? clipRectToScrollAncestors(anchorEl, rawAnchor)
      : null;
  return {
    rect,
    anchor: clippedAnchor,
  };
}

/** Bottom edge of the visible ribbon toolbar panel, or null when the ribbon is collapsed. */
function openRibbonPanelBottom(): number | null {
  const panels = document.querySelectorAll<HTMLElement>('[data-testid^="ribbon-panel-"]');
  for (const el of panels) {
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return rect.bottom;
  }
  return null;
}

function findVisibleTarget(
  selectors: readonly string[],
): { el: Element; rect: DOMRect; selector: string } | null {
  for (const sel of selectors) {
    if (sel === '__corner__') continue;
    const el = document.querySelector(sel);
    const rect = el?.getBoundingClientRect();
    if (el && rect && rect.width > 0 && rect.height > 0) {
      return { el, rect, selector: sel };
    }
  }
  return null;
}

/** Visible boxes of the elements matching `selectors`, clipped by their scroll containers. */
function regionRects(selectors: readonly string[]): RectLike[] {
  const rects: RectLike[] = [];
  for (const sel of selectors) {
    for (const el of document.querySelectorAll(sel)) {
      const raw = el.getBoundingClientRect();
      if (raw.width <= 0 || raw.height <= 0) continue;
      const clipped = clipRectToScrollAncestors(el, raw);
      if (clipped) rects.push(clipped);
    }
  }
  return rects;
}

const DOCKED_TOOL_PANEL_SELECTOR =
  '[data-testid="smart-typography-dialog"]:not([data-q-slot="dialog"]), ' +
  '[data-testid="find-replace-dialog"]:not([data-q-slot="dialog"]), ' +
  '[data-testid="craft-inspector"]:not([data-q-slot="dialog"])';

function openRightPanelRect(targetEl?: Element | null): DOMRect | null {
  const containing = targetEl?.closest(DOCKED_TOOL_PANEL_SELECTOR) ?? null;
  const el = containing ?? document.querySelector(DOCKED_TOOL_PANEL_SELECTOR);
  const rect = el?.getBoundingClientRect() ?? null;
  return rect && rect.width > 0 ? rect : null;
}

function TourFinishBurst({
  burstId,
  onComplete,
}: {
  burstId: number;
  onComplete: () => void;
}) {
  const burstRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  useTopLayer(burstRef, true, 1);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    return runConfettiCanvas(canvas, { onComplete });
  }, [burstId, onComplete]);

  if (typeof document === 'undefined') return null;
  return createPortal(
    <div
      ref={burstRef}
      key={burstId}
      className={styles.tourLayer}
      aria-hidden="true"
    >
      <canvas
        ref={canvasRef}
        className={styles.tourBurstCanvas}
        data-testid="tour-finish-burst"
      />
    </div>,
    document.body,
  );
}

function sameBox(a: Box | null, b: Box | null): boolean {
  return a === null
    ? b === null
    : b !== null && a.top === b.top && a.left === b.left && a.width === b.width && a.height === b.height;
}

/**
 * Sets or clears `--q-tour-dock-right`, which shifts centered dialogs left to keep a lane for
 * the docked card. Returns whether the property changed.
 */
function publishRightLane(on: boolean): boolean {
  const root = document.documentElement;
  const next = on ? `${TOUR_RIGHT_LANE}px` : '';
  if (root.style.getPropertyValue('--q-tour-dock-right') === next) return false;
  if (on) root.style.setProperty('--q-tour-dock-right', next);
  else root.style.removeProperty('--q-tour-dock-right');
  return true;
}

/**
 * Event-driven layout tracker for the Guided Tour: re-measures only on DOM mutations,
 * target/card/viewport resizes, scrolls, or transitions (coalesced into one animation frame),
 * keeping idle CPU at zero. While `frozen` (a step just completed) the card holds still unless
 * a modal dialog opens or resizes, in which case it immediately docks clear of the dialog.
 * With `centerIdle` (the last step) a card with no target and no dialog sits centred, on every
 * viewport, instead of in the corner or the phone banner.
 */
function useTourLayout(
  stepIndex: number,
  selectorsKey: string,
  infoSelector: string | null,
  layerRef: RefObject<HTMLElement | null>,
  cardRef: RefObject<HTMLElement | null>,
  frozen: boolean,
  centerIdle: boolean,
  setFlags: Dispatch<SetStateAction<DomFlags>>,
): { layout: TourLayout | null; infoRing: Box | null; remeasure: () => void } {
  const [layout, setLayout] = useState<TourLayout | null>(null);
  const [infoRing, setInfoRing] = useState<Box | null>(null);
  const scheduleRef = useRef<(() => void) | null>(null);
  const lastLayoutRef = useRef<TourLayout | null>(null);
  const preDialogLayoutRef = useRef<{
    stepIndex: number;
    layout: TourLayout;
    viewport: ViewportSize;
  } | null>(null);
  // The banner is short and full-width, so placement is judged on the floating card's height.
  const floatingHeight = useRef(160);
  const remeasure = useCallback(() => scheduleRef.current?.(), []);
  const commitLayout = useCallback((next: TourLayout) => {
    lastLayoutRef.current = next;
    setLayout((prev) => (sameLayout(prev, next) ? prev : next));
  }, []);
  if (!selectorsKey && layout !== null) setLayout(null);
  if ((!selectorsKey || !infoSelector) && infoRing !== null) setInfoRing(null);

  // The lane outlives a frozen step so the dialog holds still; it ends with the tour.
  useEffect(() => {
    if (!selectorsKey) {
      lastLayoutRef.current = null;
      preDialogLayoutRef.current = null;
      publishRightLane(false);
    }
  }, [selectorsKey]);
  useEffect(
    () => () => {
      publishRightLane(false);
    },
    [],
  );

  useEffect(() => {
    if (!selectorsKey) return;

    const selectors = selectorsKey.split('\n').filter(Boolean);
    const keepClear = keepClearForStep(stepIndex);

    if (frozen) {
      let frame = 0;
      let last: TourLayout | null = lastLayoutRef.current;
      let lastFlags: DomFlags | null = null;
      let observedDialog: HTMLElement | null = null;

      const resizeObserver = new ResizeObserver(() => schedule());
      if (cardRef.current) resizeObserver.observe(cardRef.current);

      const measureDialog = () => {
        frame = 0;
        const dialogEl = topOpenDialog();
        if (dialogEl !== observedDialog) {
          if (observedDialog) resizeObserver.unobserve(observedDialog);
          if (dialogEl) resizeObserver.observe(dialogEl);
          observedDialog = dialogEl;
        }

        const viewport = { width: window.innerWidth, height: window.innerHeight };
        const card = cardRef.current;
        if (card && card.dataset.placement !== 'banner' && card.offsetHeight > 0) {
          floatingHeight.current = card.offsetHeight;
        }

        let dialog = openDialogBounds(null);
        const flags: DomFlags = {
          dialogOpen: dialog !== null,
          renameDialogOpen: Boolean(document.querySelector('[data-testid="rename-node-dialog"]')),
        };
        if (!lastFlags || !sameFlags(lastFlags, flags)) {
          lastFlags = flags;
          setFlags((prev) => (sameFlags(prev, flags) ? prev : flags));
        }

        if (!dialog) {
          const cardW = tourCardWidth(false, viewport);
          const targetFound = findVisibleTarget(selectors);
          const measured = () =>
            computeLayout(
              targetFound?.rect ?? null,
              cardW,
              floatingHeight.current,
              null,
              openRightPanelRect(targetFound?.el),
              viewport,
              openRibbonPanelBottom(),
              regionRects(keepClear.strict),
              regionRects(keepClear.yielding),
            );
          if (last?.docked) {
            publishRightLane(false);
            const saved = preDialogLayoutRef.current;
            const sameSaved =
              saved !== null &&
              saved.stepIndex === stepIndex &&
              saved.viewport.width === viewport.width &&
              saved.viewport.height === viewport.height;
            const restored = sameSaved
              ? clampLayout(saved.layout, cardW, floatingHeight.current, viewport)
              : measured();
            if (!sameLayout(last, restored)) {
              last = restored;
              commitLayout(restored);
            }
            return;
          }
          if (prefersBannerTour(viewport)) {
            const next: TourLayout = {
              ring: null,
              card: { top: 0, left: 0 },
              placement: 'banner',
              arrow: 0,
              docked: false,
            };
            if (!sameLayout(last, next)) {
              last = next;
              commitLayout(next);
            }
            return;
          }
          // A step that completes before its first measure still gets a layout, so it shows.
          const held =
            last === null
              ? measured()
              : last.placement === 'banner'
                ? last
                : clampLayout(last, cardW, floatingHeight.current, viewport);
          if (!sameLayout(last, held)) {
            last = held;
            commitLayout(held);
          }
          return;
        }

        if (!last?.docked && last) {
          preDialogLayoutRef.current = { stepIndex, layout: last, viewport };
        }
        if (publishRightLane(needsDialogRightLane(dialog, viewport))) {
          dialog = openDialogBounds(null);
        }
        if (!dialog) return;

        const next = computeLayout(
          null,
          tourCardWidth(true, viewport),
          floatingHeight.current,
          dialog,
          null,
          viewport,
          openRibbonPanelBottom(),
        );
        if (!sameLayout(last, next)) {
          last = next;
          commitLayout(next);
        }
        setInfoRing(null);
      };

      const schedule = () => {
        if (frame !== 0) return;
        frame = window.requestAnimationFrame(measureDialog);
      };

      scheduleRef.current = schedule;
      const mutationObserver = new MutationObserver((records) => {
        const layer = layerRef.current;
        for (const rec of records) {
          if (layer && (rec.target === layer || layer.contains(rec.target))) continue;
          schedule();
          return;
        }
      });
      mutationObserver.observe(document.body, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['open', 'hidden', 'data-state', 'data-open'],
      });
      window.addEventListener('resize', schedule);
      schedule();

      return () => {
        scheduleRef.current = null;
        if (frame !== 0) window.cancelAnimationFrame(frame);
        resizeObserver.disconnect();
        mutationObserver.disconnect();
        window.removeEventListener('resize', schedule);
      };
    }

    let frame = 0;
    let last: TourLayout | null = lastLayoutRef.current;
    let lastInfo: Box | null = null;
    let lastFlags: DomFlags | null = null;
    let observedTarget: Element | null = null;
    // Keyed by matched selector rather than DOM node identity so remounting the same target
    // (e.g. toggling the docked left pane while scrolled in Text view) never snaps scroll back.
    let scrolledSelector: string | null = null;

    const targetResizeObserver = new ResizeObserver(() => schedule());

    const measure = () => {
      frame = 0;
      const found = findVisibleTarget(selectors);
      const targetEl = found?.el ?? null;
      if (targetEl !== observedTarget) {
        if (observedTarget) targetResizeObserver.unobserve(observedTarget);
        if (targetEl) targetResizeObserver.observe(targetEl);
        observedTarget = targetEl;
      }
      if (found && found.selector !== scrolledSelector) {
        scrolledSelector = found.selector;
        scrollElementIntoContainer(found.el, { inline: 'center', block: 'nearest', behavior: 'auto' });
      }
      const rawRect = targetEl ? targetEl.getBoundingClientRect() : null;
      const rect =
        targetEl && rawRect && rawRect.width > 0 && rawRect.height > 0
          ? clipRectToScrollAncestors(targetEl, rawRect)
          : null;

      const viewport = { width: window.innerWidth, height: window.innerHeight };
      const card = cardRef.current;
      let dialog = openDialogBounds(targetEl);
      // Re-read the dialog right after its lane changes so the first frame docks beside it.
      if (publishRightLane(Boolean(dialog && needsDialogRightLane(dialog, viewport)))) {
        dialog = openDialogBounds(targetEl);
      }
      const rightPanelRect = openRightPanelRect(targetEl);
      const flags: DomFlags = {
        dialogOpen: dialog !== null,
        renameDialogOpen: Boolean(document.querySelector('[data-testid="rename-node-dialog"]')),
      };
      if (!lastFlags || !sameFlags(lastFlags, flags)) {
        lastFlags = flags;
        setFlags((prev) => (sameFlags(prev, flags) ? prev : flags));
      }
      if (card && card.dataset.placement !== 'banner' && card.offsetHeight > 0) {
        floatingHeight.current = card.offsetHeight;
      }
      const next =
        centerIdle && !rect && !dialog
          ? centerLayout(
              tourCardWidth(false, viewport),
              floatingHeight.current,
              viewport,
              regionRects(keepClear.strict),
            )
          : computeLayout(
              rect,
              tourCardWidth(Boolean(dialog), viewport),
              floatingHeight.current,
              dialog,
              rightPanelRect,
              viewport,
              openRibbonPanelBottom(),
              regionRects(keepClear.strict),
              regionRects(keepClear.yielding),
            );
      if (!next.docked) {
        preDialogLayoutRef.current = { stepIndex, layout: next, viewport };
      }
      if (!sameLayout(last, next)) {
        last = next;
        commitLayout(next);
      }

      let nextInfo: Box | null = null;
      if (infoSelector && !dialog) {
        const infoEl = document.querySelector(infoSelector);
        const infoRect = infoEl?.getBoundingClientRect();
        const clippedInfo =
          infoEl && infoRect && infoRect.width > 0 && infoRect.height > 0
            ? clipRectToScrollAncestors(infoEl, infoRect)
            : null;
        if (clippedInfo) {
          nextInfo = ringAround(clippedInfo, viewport);
        }
      }
      if (!sameBox(lastInfo, nextInfo)) {
        lastInfo = nextInfo;
        setInfoRing(nextInfo);
      }
    };

    const schedule = () => {
      if (frame !== 0) return;
      frame = window.requestAnimationFrame(measure);
    };

    scheduleRef.current = schedule;
    const resizeObserver = new ResizeObserver(() => schedule());
    resizeObserver.observe(document.body);
    if (cardRef.current) resizeObserver.observe(cardRef.current);

    const mutationObserver = new MutationObserver((records) => {
      const layer = layerRef.current;
      for (const rec of records) {
        if (layer && (rec.target === layer || layer.contains(rec.target))) continue;
        schedule();
        return;
      }
    });
    mutationObserver.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: [
        'open',
        'hidden',
        'style',
        'class',
        'data-state',
        'data-open',
        'aria-selected',
        'aria-expanded',
        'data-ribbon-collapsed',
      ],
    });

    window.addEventListener('resize', schedule);
    window.addEventListener('scroll', schedule, true);
    document.addEventListener('transitionend', schedule, true);
    document.addEventListener('transitioncancel', schedule, true);
    document.addEventListener('animationend', schedule, true);
    // The block holding focus is kept clear, and focus moves without any resize or mutation.
    document.addEventListener('focusin', schedule);
    document.addEventListener('focusout', schedule);
    schedule();

    return () => {
      scheduleRef.current = null;
      if (frame !== 0) window.cancelAnimationFrame(frame);
      resizeObserver.disconnect();
      targetResizeObserver.disconnect();
      mutationObserver.disconnect();
      window.removeEventListener('resize', schedule);
      window.removeEventListener('scroll', schedule, true);
      document.removeEventListener('transitionend', schedule, true);
      document.removeEventListener('transitioncancel', schedule, true);
      document.removeEventListener('animationend', schedule, true);
      document.removeEventListener('focusin', schedule);
      document.removeEventListener('focusout', schedule);
    };
  }, [stepIndex, selectorsKey, infoSelector, layerRef, cardRef, frozen, centerIdle, setFlags, commitLayout]);
  return { layout, infoRing, remeasure };
}

/**
 * While the card is a banner, publishes its height as `--q-tour-dock-top` so dialogs move down
 * under it, then re-measures so the ring follows the moved anchor.
 */
function useBannerDock(
  banner: boolean,
  cardRef: RefObject<HTMLElement | null>,
  remeasure: () => void,
): void {
  useLayoutEffect(() => {
    const card = cardRef.current;
    if (!banner || !card) return;
    const root = document.documentElement;
    const publish = () => {
      const next = `${Math.ceil(card.getBoundingClientRect().height)}px`;
      if (root.style.getPropertyValue('--q-tour-dock-top') === next) return;
      root.style.setProperty('--q-tour-dock-top', next);
      remeasure();
    };
    publish();
    const observer = new ResizeObserver(publish);
    observer.observe(card);
    return () => {
      observer.disconnect();
      root.style.removeProperty('--q-tour-dock-top');
    };
  }, [banner, cardRef, remeasure]);
}

/** Top-layer guided tour overlay; keeps finish burst alive after the tour closes. */
export function GuidedTour() {
  const tourActive = useStudioSelector((s) => s.tourStep !== null && s.structure !== null);
  const [finishBurstId, setFinishBurstId] = useState<number | null>(null);
  const clearFinishBurst = useCallback(() => setFinishBurstId(null), []);

  useEffect(() => () => stopConfettiSound(), []);

  useEffect(() => {
    if (finishBurstId === null) return;
    // Safety ceiling in case a background tab throttles requestAnimationFrame.
    const id = window.setTimeout(
      () => setFinishBurstId(null),
      DEFAULT_CONFETTI_MAX_DURATION_MS + 300,
    );
    return () => window.clearTimeout(id);
  }, [finishBurstId]);

  return (
    <>
      {typeof document !== 'undefined' &&
        createPortal(
          <div data-testid="tour-layer-host">
            {tourActive && <GuidedTourOverlay onFinishBurst={setFinishBurstId} />}
          </div>,
          document.body,
        )}
      {finishBurstId !== null && (
        <TourFinishBurst burstId={finishBurstId} onComplete={clearFinishBurst} />
      )}
    </>
  );
}

function GuidedTourOverlay({ onFinishBurst }: { onFinishBurst: (burstId: number) => void }) {
  const { t } = useI18n();
  const studio = useStudioShallow((s) => ({
    tourStep: s.tourStep,
    tourRunId: s.tourRunId,
    setTourStep: s.setTourStep,
    finishTutorial: s.finishTutorial,
    pushToast: s.pushToast,
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeChapter: s.activeChapter,
    previewSpreadPage: s.previewSpreadPage,
    activeSpreadPage: s.activeSpreadPage,
    smartTypographyCount: s.smartTypographyCount,
    canvasView: s.canvasView,
    leftPaneOpen: s.leftPaneOpen,
    rightToolPanel: s.rightToolPanel,
    ribbonTab: s.ribbonTab,
    ribbonSheetOpen: s.ribbonSheetOpen,
    renamedNodeCount: s.renamedNodeCount,
    selectedNodeId: s.selectedNodeId,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    activeModal: s.activeModal,
    sawBookOptions: s.sawBookOptions,
    inspectorOpen: s.inspectorOpen,
    setInspectorTab: s.setInspectorTab,
    imposedOutput: s.imposedOutput,
    sawImposeOptions: s.sawImposeOptions,
    exportedArchiveCount: s.exportedArchiveCount,
    sawCommandPaletteSearch: s.sawCommandPaletteSearch,
    switchCanvasView: s.switchCanvasView,
    setRibbonTab: s.setRibbonTab,
    setCanvasView: s.setCanvasView,
  }));

  const {
    tourStep,
    tourRunId,
    setTourStep,
    finishTutorial,
    pushToast,
    activeChapter,
    activeModal,
    canvasView,
    inspectorOpen,
    setInspectorTab,
    diagnostics,
  } = studio;

  const imagesModalOpen = activeModal?.kind === 'images';
  const signaturesDialogOpen = activeModal?.kind === 'signatures';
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
  const [sawInspector, setSawInspector] = useState(false);
  const [seenViews, setSeenViews] = useState<ReadonlySet<CanvasViewMode>>(() => new Set());
  const [markerRemoved, setMarkerRemoved] = useState(false);

  useEffect(() => {
    const id = window.setTimeout(() => {
      setSawImages(false);
      setSawSignaturesMap(false);
      setSawInspector(false);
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
    if (active && stepIndex === STEP.statusAndHealth && inspectorOpen && !sawInspector) {
      const id = window.setTimeout(() => setSawInspector(true), 0);
      return () => window.clearTimeout(id);
    }
  }, [active, stepIndex, inspectorOpen, sawInspector]);

  useEffect(() => {
    if (
      active &&
      stepIndex === STEP.statusAndHealth &&
      inspectorOpen &&
      (diagnostics?.image_warnings.length ?? 0) > 0
    ) {
      setInspectorTab('images');
    }
  }, [active, stepIndex, inspectorOpen, diagnostics?.image_warnings.length, setInspectorTab]);

  // DOM flags come from the layout observer; `done` never depends on them.
  const [domFlags, setDomFlags] = useState<DomFlags>(NO_DOM_FLAGS);
  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const phoneLayout = usePhoneLayout();
  const resolved = resolveStep(stepIndex, studio, {
    markerRemoved,
    sawImages,
    sawSignaturesMap,
    sawInspector,
    seenViews,
    coarsePointer,
    phoneLayout,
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
  const infoSelector = active ? (resolved.infoSelector ?? null) : null;
  const {
    layout,
    infoRing: rawInfoRing,
    remeasure,
  } = useTourLayout(
    stepIndex,
    selectorsKey,
    infoSelector,
    layerRef,
    cardRef,
    celebrating,
    isLast,
    setDomFlags,
  );
  useBannerDock(active && layout?.placement === 'banner', cardRef, remeasure);
  const body: MessageKey =
    domFlags.dialogOpen && !DIALOG_BODIES.has(resolved.body) && !celebrating
      ? 'tour.dialogOpen'
      : resolved.body;

  useEffect(() => {
    if (!celebrating) return;
    const id = window.setTimeout(() => setTourStep(stepIndex + 1), CELEBRATE_MS);
    return () => window.clearTimeout(id);
  }, [celebrating, stepIndex, setTourStep]);

  // The horn's audio output is opened and its sample decoded on arrival at the last step (a page
  // the user has already clicked may start audio) and again on each gesture there, so Finish
  // starts it on a running context instead of clipping its opening.
  useEffect(() => {
    if (!active || !isLast || prefersReducedMotion()) return;
    preloadConfettiSound();
    if (navigator.userActivation?.hasBeenActive) primeConfettiSound();
    window.addEventListener('pointerdown', primeConfettiSound, true);
    window.addEventListener('keydown', primeConfettiSound, true);
    return () => {
      window.removeEventListener('pointerdown', primeConfettiSound, true);
      window.removeEventListener('keydown', primeConfettiSound, true);
    };
  }, [active, isLast]);

  const exitTour = useCallback(
    () =>
      leaveTour(
        isLast,
        {
          close: isLast ? finishTutorial : () => setTourStep(null),
          celebrate: () => {
            playConfettiSound();
            onFinishBurst(Date.now());
          },
          announceDone: () => pushToast('ok', t(coarsePointer ? 'tour.doneTouch' : 'tour.done')),
        },
        prefersReducedMotion(),
      ),
    [isLast, setTourStep, finishTutorial, onFinishBurst, pushToast, t, coarsePointer],
  );

  // The first placement and transitions to or from the full-width top banner appear in place;
  // only moves between floating/docked positions glide. A switch to or from the banner plays a
  // short entrance where the card lands (`data-switch`, cleared when it ends) so the eye follows.
  const [settled, setSettled] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [prevPlacement, setPrevPlacement] = useState<Placement | null>(null);
  const currentPlacement = layout?.placement ?? null;
  if (currentPlacement !== prevPlacement) {
    setPrevPlacement(currentPlacement);
    if ((!currentPlacement || prevPlacement === 'banner' || currentPlacement === 'banner') && settled) {
      setSettled(false);
    }
    if (!currentPlacement) {
      setSwitching(false);
    } else if (prevPlacement && (prevPlacement === 'banner' || currentPlacement === 'banner')) {
      setSwitching(true);
    }
  }
  useEffect(() => {
    if (!layout || settled) return;
    const id = window.requestAnimationFrame(() => setSettled(true));
    return () => window.cancelAnimationFrame(id);
  }, [layout, settled]);
  useEffect(() => {
    const el = cardRef.current;
    if (!switching || !el) return;
    const onCancel = (e: Event) => {
      if (e.target === el) setSwitching(false);
    };
    el.addEventListener('animationcancel', onCancel);
    return () => el.removeEventListener('animationcancel', onCancel);
  }, [switching]);

  useEffect(() => {
    if (!active) return;
    // Capture phase, so an open dialog is seen BEFORE its own Escape handler unmounts it:
    // Escape closes only the open dialog, never the tour.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      if (
        document.querySelector(
          '[role="dialog"], [role="alertdialog"], [data-q-sheet], [data-testid="craft-inspector"], [data-testid="smart-typography-dialog"], [data-testid="find-replace-dialog"], [data-testid="quick-find-bar"], [data-testid="left-pane-drawer"]',
        )
      ) {
        return;
      }
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) {
        return;
      }
      const openListbox = Array.from(document.querySelectorAll<HTMLElement>('[role="listbox"]')).some(
        (el) => el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0,
      );
      if (openListbox) return;
      exitTour();
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [active, exitTour]);

  if (!active || tourStep === null) return null;
  const ring = celebrating ? null : (layout?.ring ?? null);
  const infoRing = celebrating ? null : rawInfoRing;

  return (
    <div ref={layerRef} className={styles.tourLayer}>
      {infoRing && (
        <div
          className={styles.tourInfoBeacon}
          style={{
            top: infoRing.top,
            left: infoRing.left,
            width: infoRing.width,
            height: infoRing.height,
          }}
          data-testid="tour-info-beacon"
          aria-hidden="true"
        />
      )}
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
        data-arrow-edge={arrowEdge(layout?.placement ?? 'corner') ?? 'none'}
        data-docked={layout?.docked ? 'true' : undefined}
        data-placed={layout ? 'true' : undefined}
        data-settled={settled ? 'true' : undefined}
        data-switch={switching ? 'true' : undefined}
        data-celebrating={celebrating ? 'true' : undefined}
        onAnimationEnd={(e) => {
          if (e.target === e.currentTarget) setSwitching(false);
        }}
        style={{
          top: layout?.card.top ?? 0,
          left: layout?.card.left ?? 0,
          ['--tour-arrow' as string]: `${layout?.arrow ?? 0}px`,
        }}
        aria-label={t('tour.label')}
        aria-live="polite"
        data-testid="tour-bar"
        data-q-persistent-overlay=""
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
          {resolved.done && (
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
            onClick={exitTour}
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
            onClick={() => (isLast ? exitTour() : setTourStep(stepIndex + 1))}
          >
            {isLast ? t('tour.finish') : t('tour.next')}
          </QButton>
        </div>
      </section>
    </div>
  );
}

/** Confirms replacing the open book with the tutorial book. */
export function TutorialConfirmDialog(): ReactNode {
  const { t } = useI18n();
  const { tutorialConfirmOpen, hasBook, setTutorialConfirmOpen, startTutorial } = useStudioShallow((s) => ({
    tutorialConfirmOpen: s.activeModal?.kind === 'tutorialConfirm',
    hasBook: s.structure !== null,
    setTutorialConfirmOpen: s.setTutorialConfirmOpen,
    startTutorial: s.startTutorial,
  }));
  return (
    <QDialog
      open={tutorialConfirmOpen}
      onOpenChange={setTutorialConfirmOpen}
      title={t(hasBook ? 'tour.confirmTitle' : 'bookshelf.tutorialRestartTitle')}
      size="sm"
      testId="tutorial-confirm-dialog"
      confirm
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
            {t(hasBook ? 'tour.confirmOpen' : 'bookshelf.tutorialRestart')}
          </QButton>
        </>
      }
    >
      <p style={{ margin: 0, fontSize: 'var(--q-text-md)', color: 'var(--q-ink-secondary)' }}>
        {t(hasBook ? 'tour.confirmBody' : 'bookshelf.tutorialRestartBody')}
      </p>
    </QDialog>
  );
}
