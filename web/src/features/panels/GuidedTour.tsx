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
import { dialogExitButton, QBadge, QButton, QDialog, useTopLayer } from '@/ui';
import styles from './GuidedTour.module.css';
import {
  type Box,
  computeLayout,
  type DialogBounds,
  needsDialogRightLane,
  ringAround,
  sameLayout,
  TOUR_DOCKED_WIDTH,
  TOUR_RIGHT_LANE,
  type TourLayout,
} from './tourLayout';
import {
  CELEBRATE_MS,
  DIALOG_BODIES,
  type DomFlags,
  firstChapterId,
  focusStepContext,
  NO_DOM_FLAGS,
  resolveStep,
  sameFlags,
  STEP,
  TOUR_STEP_TITLES,
} from './tourSteps';

export { TOUR_STEP_TITLES };

/** Topmost visible modal dialog element, or null when none is open. */
function topOpenDialog(): HTMLElement | null {
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"], [role="alertdialog"]');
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
  const anchor = (
    target && el.contains(target) ? target : dialogExitButton(el)
  )?.getBoundingClientRect();
  return {
    rect,
    anchor: anchor && anchor.width > 0 && anchor.height > 0 ? anchor : null,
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

const FINISH_BURST_MS = 900;

interface FinishBurst {
  x: number;
  y: number;
  id: number;
}

const FINISH_FLECKS = [
  { dx: -72, dy: -58, rot: -155, delay: 0, w: 6, h: 10, color: 'var(--q-gilt)' },
  { dx: -34, dy: -82, rot: 120, delay: 20, w: 5, h: 9, color: 'var(--q-accent-fill)' },
  { dx: 14, dy: -86, rot: -95, delay: 10, w: 7, h: 6, color: 'var(--q-gilt)' },
  { dx: 62, dy: -66, rot: 165, delay: 35, w: 5, h: 10, color: 'var(--q-ok)' },
  { dx: 86, dy: -20, rot: -130, delay: 15, w: 6, h: 8, color: 'var(--q-accent-fill)' },
  { dx: 74, dy: 30, rot: 105, delay: 45, w: 5, h: 9, color: 'var(--q-gilt)' },
  { dx: 28, dy: 54, rot: -170, delay: 25, w: 6, h: 6, color: 'var(--q-page-edge)' },
  { dx: -26, dy: 52, rot: 140, delay: 10, w: 5, h: 10, color: 'var(--q-ok)' },
  { dx: -78, dy: 22, rot: -105, delay: 40, w: 7, h: 6, color: 'var(--q-accent-fill)' },
  { dx: -86, dy: -18, rot: 150, delay: 30, w: 5, h: 9, color: 'var(--q-page-edge)' },
  { dx: -12, dy: -54, rot: 80, delay: 55, w: 5, h: 8, color: 'var(--q-gilt)' },
  { dx: 42, dy: -40, rot: -115, delay: 50, w: 6, h: 7, color: 'var(--q-accent-fill)' },
  { dx: -52, dy: -22, rot: 95, delay: 40, w: 5, h: 7, color: 'var(--q-ok)' },
  { dx: 50, dy: 6, rot: -85, delay: 20, w: 6, h: 8, color: 'var(--q-gilt)' },
] as const;

function TourFinishBurst({ burst }: { burst: FinishBurst }) {
  const burstRef = useRef<HTMLDivElement | null>(null);
  useTopLayer(burstRef, true, 1);

  if (typeof document === 'undefined') return null;
  return createPortal(
    <div
      ref={burstRef}
      key={burst.id}
      className={styles.tourLayer}
      aria-hidden="true"
    >
      <div
        className={styles.tourBurst}
        style={{ top: burst.y, left: burst.x }}
        data-testid="tour-finish-burst"
      >
        {FINISH_FLECKS.map((f, i) => (
          <span
            key={i}
            className={styles.tourFleck}
            style={{
              width: f.w,
              height: f.h,
              background: f.color,
              ['--dx' as string]: `${f.dx}px`,
              ['--dy' as string]: `${f.dy}px`,
              ['--rot' as string]: `${f.rot}deg`,
              animationDelay: `${f.delay}ms`,
            }}
          />
        ))}
      </div>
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
 */
function useTourLayout(
  selectorsKey: string,
  infoSelector: string | null,
  layerRef: RefObject<HTMLElement | null>,
  cardRef: RefObject<HTMLElement | null>,
  frozen: boolean,
  setFlags: Dispatch<SetStateAction<DomFlags>>,
): { layout: TourLayout | null; infoRing: Box | null; remeasure: () => void } {
  const [layout, setLayout] = useState<TourLayout | null>(null);
  const [infoRing, setInfoRing] = useState<Box | null>(null);
  const scheduleRef = useRef<(() => void) | null>(null);
  const lastLayoutRef = useRef<TourLayout | null>(null);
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

    if (frozen) {
      let frame = 0;
      let last: TourLayout | null = lastLayoutRef.current;
      let lastFlags: DomFlags | null = null;
      let preDialogLayout: TourLayout | null = last?.docked ? null : last;
      let preDialogViewport = { width: window.innerWidth, height: window.innerHeight };
      let observedDialog: HTMLElement | null = null;

      const dialogResizeObserver = new ResizeObserver(() => schedule());

      const measureDialog = () => {
        frame = 0;
        const dialogEl = topOpenDialog();
        if (dialogEl !== observedDialog) {
          if (observedDialog) dialogResizeObserver.unobserve(observedDialog);
          if (dialogEl) dialogResizeObserver.observe(dialogEl);
          observedDialog = dialogEl;
        }

        const viewport = { width: window.innerWidth, height: window.innerHeight };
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
          if (!last?.docked) return;
          publishRightLane(false);
          const sameViewport =
            viewport.width === preDialogViewport.width &&
            viewport.height === preDialogViewport.height;
          const restored =
            preDialogLayout && sameViewport
              ? preDialogLayout
              : computeLayout(
                  null,
                  cardRef.current?.offsetWidth ?? 344,
                  floatingHeight.current,
                  null,
                  null,
                  viewport,
                  openRibbonPanelBottom(),
                );
          if (!sameLayout(last, restored)) {
            last = restored;
            commitLayout(restored);
          }
          return;
        }

        if (!last?.docked && last) {
          preDialogLayout = last;
          preDialogViewport = viewport;
        }
        if (publishRightLane(needsDialogRightLane(dialog, viewport))) {
          dialog = openDialogBounds(null);
        }
        if (!dialog) return;

        const card = cardRef.current;
        if (card && card.dataset.placement !== 'banner') {
          floatingHeight.current = card.offsetHeight;
        }
        const next = computeLayout(
          null,
          Math.min(TOUR_DOCKED_WIDTH, viewport.width - 24),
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
        dialogResizeObserver.disconnect();
        mutationObserver.disconnect();
        window.removeEventListener('resize', schedule);
      };
    }

    const selectors = selectorsKey.split('\n').filter(Boolean);
    let frame = 0;
    let last: TourLayout | null = lastLayoutRef.current;
    let lastInfo: Box | null = null;
    let lastFlags: DomFlags | null = null;
    let observedTarget: Element | null = null;

    const targetResizeObserver = new ResizeObserver(() => schedule());

    const measure = () => {
      frame = 0;
      let targetEl: Element | null = null;
      let rect: DOMRect | null = null;
      for (const sel of selectors) {
        const el = document.querySelector(sel);
        const r = el?.getBoundingClientRect();
        if (el && r && r.width > 0 && r.height > 0) {
          targetEl = el;
          rect = r;
          break;
        }
      }
      if (targetEl !== observedTarget) {
        if (observedTarget) targetResizeObserver.unobserve(observedTarget);
        if (targetEl) targetResizeObserver.observe(targetEl);
        observedTarget = targetEl;
      }

      const viewport = { width: window.innerWidth, height: window.innerHeight };
      const card = cardRef.current;
      let dialog = openDialogBounds(targetEl);
      // Re-read the dialog right after its lane changes so the first frame docks beside it.
      if (publishRightLane(Boolean(dialog && needsDialogRightLane(dialog, viewport)))) {
        dialog = openDialogBounds(targetEl);
      }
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
      if (card && card.dataset.placement !== 'banner') floatingHeight.current = card.offsetHeight;
      const next = computeLayout(
        rect,
        dialog ? Math.min(TOUR_DOCKED_WIDTH, viewport.width - 24) : (card?.offsetWidth ?? 344),
        floatingHeight.current,
        dialog,
        rightPanelRect && rightPanelRect.width > 0 ? rightPanelRect : null,
        viewport,
        openRibbonPanelBottom(),
      );
      if (!sameLayout(last, next)) {
        last = next;
        commitLayout(next);
      }

      let nextInfo: Box | null = null;
      if (infoSelector && !dialog) {
        const infoRect = document.querySelector(infoSelector)?.getBoundingClientRect();
        if (infoRect && infoRect.width > 0 && infoRect.height > 0) {
          nextInfo = ringAround(infoRect, viewport);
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
    };
  }, [selectorsKey, infoSelector, layerRef, cardRef, frozen, setFlags, commitLayout]);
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
  const [finishBurst, setFinishBurst] = useState<FinishBurst | null>(null);

  useEffect(() => {
    if (!finishBurst) return;
    const id = window.setTimeout(() => setFinishBurst(null), FINISH_BURST_MS);
    return () => window.clearTimeout(id);
  }, [finishBurst]);

  return (
    <>
      {tourActive && <GuidedTourOverlay onFinishBurst={setFinishBurst} />}
      {finishBurst && <TourFinishBurst burst={finishBurst} />}
    </>
  );
}

function GuidedTourOverlay({ onFinishBurst }: { onFinishBurst: (burst: FinishBurst) => void }) {
  const { t } = useI18n();
  const studio = useStudioShallow((s) => ({
    tourStep: s.tourStep,
    tourRunId: s.tourRunId,
    setTourStep: s.setTourStep,
    pushToast: s.pushToast,
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeChapter: s.activeChapter,
    previewSpreadPage: s.previewSpreadPage,
    activeSpreadPage: s.activeSpreadPage,
    smartTypographyCount: s.smartTypographyCount,
    canvasView: s.canvasView,
    rightToolPanel: s.rightToolPanel,
    ribbonTab: s.ribbonTab,
    renamedNodeCount: s.renamedNodeCount,
    selectedNodeId: s.selectedNodeId,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    bookOptionsOpen: s.bookOptionsOpen,
    sawBookOptions: s.sawBookOptions,
    inspectorOpen: s.inspectorOpen,
    setInspectorTab: s.setInspectorTab,
    imagesModalOpen: s.imagesModalOpen,
    imposedOutput: s.imposedOutput,
    imposeOptionsOpen: s.imposeOptionsOpen,
    sawImposeOptions: s.sawImposeOptions,
    signaturesDialogOpen: s.signaturesDialogOpen,
    exportedArchiveCount: s.exportedArchiveCount,
    commandPaletteOpen: s.commandPaletteOpen,
    sawCommandPaletteSearch: s.sawCommandPaletteSearch,
    switchCanvasView: s.switchCanvasView,
    setRibbonTab: s.setRibbonTab,
    setCanvasView: s.setCanvasView,
  }));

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
  const resolved = resolveStep(stepIndex, studio, {
    markerRemoved,
    sawImages,
    sawSignaturesMap,
    sawInspector,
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
  const infoSelector = active ? (resolved.infoSelector ?? null) : null;
  const {
    layout,
    infoRing: rawInfoRing,
    remeasure,
  } = useTourLayout(
    selectorsKey,
    infoSelector,
    layerRef,
    cardRef,
    celebrating,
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
  const infoRing = celebrating ? null : rawInfoRing;

  return createPortal(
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
                const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
                const origin = (
                  cardRef.current?.querySelector('[data-testid="tour-next"]') ?? cardRef.current
                )?.getBoundingClientRect();
                if (!reduced && origin && origin.width > 0) {
                  const pad = 96;
                  onFinishBurst({
                    x: Math.round(
                      Math.min(Math.max(pad, origin.left + origin.width / 2), window.innerWidth - pad),
                    ),
                    y: Math.round(
                      Math.min(Math.max(pad, origin.top + origin.height / 2), window.innerHeight - pad),
                    ),
                    id: Date.now(),
                  });
                }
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
  const { tutorialConfirmOpen, setTutorialConfirmOpen, startTutorial } = useStudioShallow((s) => ({
    tutorialConfirmOpen: s.tutorialConfirmOpen,
    setTutorialConfirmOpen: s.setTutorialConfirmOpen,
    startTutorial: s.startTutorial,
  }));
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
