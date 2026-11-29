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
import {
  type CanvasViewMode,
  TUTORIAL_STEP_COUNT,
  useStudioShallow,
} from '@/state/studioStore';
import { dialogExitButton, QBadge, QButton, QDialog, useTopLayer } from '@/ui';
import styles from './GuidedTour.module.css';
import { computeLayout, type DialogBounds, sameLayout, type TourLayout } from './tourLayout';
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

/** Bottom edge of the visible ribbon toolbar panel, or null when the ribbon is collapsed. */
function openRibbonPanelBottom(): number | null {
  const panels = document.querySelectorAll<HTMLElement>('[data-testid^="ribbon-panel-"]');
  for (const el of panels) {
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return rect.bottom;
  }
  return null;
}

/**
 * Event-driven layout tracker for the Guided Tour: re-measures only on DOM mutations,
 * target/card/viewport resizes, scrolls, or transitions (coalesced into one animation frame),
 * keeping idle CPU at zero. While `frozen` (a step just completed) the card and ring hold still.
 */
function useTourLayout(
  selectorsKey: string,
  layerRef: RefObject<HTMLElement | null>,
  cardRef: RefObject<HTMLElement | null>,
  frozen: boolean,
  setFlags: Dispatch<SetStateAction<DomFlags>>,
) {
  const [layout, setLayout] = useState<TourLayout | null>(null);
  if (!selectorsKey && layout !== null) setLayout(null);

  useEffect(() => {
    if (!selectorsKey || frozen) return;
    const selectors = selectorsKey.split('\n').filter(Boolean);
    let frame = 0;
    let last: TourLayout | null = null;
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
        { width: window.innerWidth, height: window.innerHeight },
        openRibbonPanelBottom(),
      );
      if (!sameLayout(last, next)) {
        last = next;
        setLayout(next);
      }
    };

    const schedule = () => {
      if (frame !== 0) return;
      frame = window.requestAnimationFrame(measure);
    };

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
  }, [selectorsKey, layerRef, cardRef, frozen, setFlags]);
  return layout;
}

/**
 * Guided Tour: promotes into the browser's Top Layer above modal backdrops (never blurred),
 * rings only the exact control for the current step, and, while a dialog is open, rings and
 * points at that dialog's exit button from beside it, never over its title bar.
 */
export function GuidedTour() {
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
    signaturesDialogOpen: s.signaturesDialogOpen,
    exportedArchiveCount: s.exportedArchiveCount,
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

  // DOM flags come from the layout observer; `done` never depends on them.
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
  const layout = useTourLayout(selectorsKey, layerRef, cardRef, celebrating, setDomFlags);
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
