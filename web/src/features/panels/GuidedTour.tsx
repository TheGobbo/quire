import { ArrowLeft, ChevronRight, GraduationCap, X } from '@/ui/icons';
import { type ReactNode, type RefObject, useEffect, useRef, useState } from 'react';
import { type MessageKey, useI18n } from '@/i18n';
import { TUTORIAL_STEP_COUNT, useStudio } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';

type Studio = ReturnType<typeof useStudio>;

interface TourAction {
  label: MessageKey;
  testId: string;
  run: (studio: Studio) => Promise<unknown> | void;
}

interface TourStep {
  title: MessageKey;
  body: MessageKey;
  actions: TourAction[];
  /**
   * `data-testid`s of what this step teaches, in order of preference: the first one present on
   * screen is unmasked and the callout card is placed beside it.
   */
  targets: string[];
}

function firstChapterId(studio: Studio): number | null {
  return studio.structure?.volumes[0]?.first_node ?? studio.structure?.tree[0]?.id ?? null;
}

/** The six-step walkthrough that rides on top of the "Pip the Bindery Mouse" tutorial book. */
const STEPS: TourStep[] = [
  {
    title: 'tour.step1.title',
    targets: ['spread-book', 'svg-preview-stage', 'spread-stage'],
    body: 'tour.step1.body',
    actions: [
      {
        label: 'tour.step1.action',
        testId: 'tour-action-turn-page',
        run: (s) => {
          s.setCanvasView('spread');
          s.turnSpread('next');
        },
      },
    ],
  },
  {
    title: 'tour.step2.title',
    targets: ['text-edit-view', 'view-mode-edit'],
    body: 'tour.step2.body',
    actions: [
      {
        label: 'tour.step2.action',
        testId: 'tour-action-fix-typo',
        run: async (s) => {
          s.setRibbonTab('edit');
          const first = firstChapterId(s);
          if (first !== null) await s.selectNode(first, true);
          await s.replaceText({
            find: 'teh',
            replace: 'the',
            caseSensitive: true,
            dryRun: false,
            includeTitles: false,
          });
        },
      },
      {
        label: 'tour.step2.action2',
        testId: 'tour-action-smart-quotes',
        run: (s) => s.applySmartTypography({ dryRun: false }),
      },
    ],
  },
  {
    title: 'tour.step3.title',
    targets: ['ribbon-panel-typeset', 'ribbon-tab-typeset'],
    body: 'tour.step3.body',
    actions: [
      {
        label: 'tour.step3.action2',
        testId: 'tour-action-compile',
        run: (s) => s.compileActiveVolume(),
      },
    ],
  },
  {
    title: 'tour.step4.title',
    targets: ['craft-inspector', 'status-inspector-toggle'],
    body: 'tour.step4.body',
    actions: [
      {
        label: 'tour.step4.action',
        testId: 'tour-action-inspector',
        run: async (s) => {
          if (!s.diagnostics) await s.compileActiveVolume();
          s.setInspectorTab('images');
          s.setInspectorOpen(true);
        },
      },
    ],
  },
  {
    title: 'tour.step5.title',
    targets: ['images-dialog', 'ribbon-open-images'],
    body: 'tour.step5.body',
    actions: [
      {
        label: 'tour.step5.action',
        testId: 'tour-action-images',
        run: (s) => {
          s.setRibbonTab('edit');
          s.setImagesModalOpen(true);
        },
      },
    ],
  },
  {
    title: 'tour.step6.title',
    targets: ['imposed-sheet-stage', 'ribbon-tab-impose'],
    body: 'tour.step6.body',
    actions: [
      {
        label: 'tour.step6.action',
        testId: 'tour-action-impose',
        run: (s) => {
          s.setInspectorOpen(false);
          s.setRibbonTab('impose');
          return s.imposeActiveVolume(false);
        },
      },
    ],
  },
];

if (STEPS.length !== TUTORIAL_STEP_COUNT) {
  throw new Error('Tutorial step count mismatch');
}

interface Box {
  top: number;
  left: number;
  width: number;
  height: number;
}

type Placement = 'below' | 'above' | 'right' | 'left' | 'inside';

interface Layout {
  hole: Box | null;
  card: { top: number; left: number };
  placement: Placement;
  /** Arrow offset along the card edge that faces the target. */
  arrow: number;
  /** A modal dialog brings its own backdrop, so the dim mask steps aside. */
  dialogOpen?: boolean;
}

const GAP = 14;
const MARGIN = 12;
const HOLE_PAD = 4;

function sameLayout(a: Layout | null, b: Layout): boolean {
  return (
    a !== null &&
    a.placement === b.placement &&
    a.dialogOpen === b.dialogOpen &&
    a.arrow === b.arrow &&
    a.card.top === b.card.top &&
    a.card.left === b.card.left &&
    JSON.stringify(a.hole) === JSON.stringify(b.hole)
  );
}

/** Places the callout next to the target: below, above, right, left, else inside its corner. */
function computeLayout(target: DOMRect | null, cardW: number, cardH: number): Layout {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const clampX = (x: number) => Math.round(Math.min(Math.max(MARGIN, x), vw - cardW - MARGIN));
  const clampY = (y: number) => Math.round(Math.min(Math.max(MARGIN, y), vh - cardH - MARGIN));
  if (!target) {
    return {
      hole: null,
      card: { top: clampY((vh - cardH) / 2), left: clampX((vw - cardW) / 2) },
      placement: 'inside',
      arrow: 0,
    };
  }
  // Keep the ring fully on screen (targets can touch the window edges).
  const holeLeft = Math.max(3, target.left - HOLE_PAD);
  const holeTop = Math.max(3, target.top - HOLE_PAD);
  const hole = {
    top: Math.round(holeTop),
    left: Math.round(holeLeft),
    width: Math.round(Math.min(vw - 3, target.right + HOLE_PAD) - holeLeft),
    height: Math.round(Math.min(vh - 3, target.bottom + HOLE_PAD) - holeTop),
  };
  const cx = target.left + target.width / 2;
  const cy = target.top + target.height / 2;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(24, cx - left), cardW - 24));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(24, cy - top), cardH - 24));
  if (target.bottom + GAP + cardH + MARGIN <= vh) {
    const left = clampX(cx - cardW / 2);
    return { hole, card: { top: Math.round(target.bottom + GAP), left }, placement: 'below', arrow: arrowX(left) };
  }
  if (target.top - GAP - cardH - MARGIN >= 0) {
    const left = clampX(cx - cardW / 2);
    return { hole, card: { top: Math.round(target.top - GAP - cardH), left }, placement: 'above', arrow: arrowX(left) };
  }
  if (target.right + GAP + cardW + MARGIN <= vw) {
    const top = clampY(cy - cardH / 2);
    return { hole, card: { top, left: Math.round(target.right + GAP) }, placement: 'right', arrow: arrowY(top) };
  }
  if (target.left - GAP - cardW - MARGIN >= 0) {
    const top = clampY(cy - cardH / 2);
    return { hole, card: { top, left: Math.round(target.left - GAP - cardW) }, placement: 'left', arrow: arrowY(top) };
  }
  // Large targets (a spread or the whole canvas): float the card in the bottom-left corner,
  // over the empty verso side beside page 1.
  return {
    hole,
    card: {
      // Stay above the floating page pill at the bottom of the canvas.
      top: clampY(target.bottom - cardH - 72),
      left: clampX(target.left + 24),
    },
    placement: 'inside',
    arrow: 0,
  };
}

/**
 * Follows the first visible target and the card's own size every animation frame, updating state
 * only when the geometry actually changes (targets move as views, ribbon tabs and dialogs change).
 */
function useTourLayout(targets: string[] | null, cardRef: RefObject<HTMLElement | null>) {
  const [layout, setLayout] = useState<Layout | null>(null);
  useEffect(() => {
    if (!targets) return;
    let frame = 0;
    let last: Layout | null = null;
    const tick = () => {
      let rect: DOMRect | null = null;
      for (const id of targets) {
        const el = document.querySelector(`[data-testid="${id}"]`);
        const r = el?.getBoundingClientRect();
        if (r && r.width > 0 && r.height > 0) {
          rect = r;
          break;
        }
      }
      const card = cardRef.current;
      const next = {
        ...computeLayout(rect, card?.offsetWidth ?? 400, card?.offsetHeight ?? 220),
        dialogOpen: Boolean(document.querySelector('[role="dialog"]')),
      };
      if (!sameLayout(last, next)) {
        last = next;
        setLayout(next);
      }
      frame = window.requestAnimationFrame(tick);
    };
    frame = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frame);
  }, [targets, cardRef]);
  return layout;
}

/**
 * Coach-mark Guided Tour: dims the Studio around the control a step teaches and floats a callout
 * card beside it, without changing the Studio layout. The mask is purely visual, so the UI under it
 * stays fully usable (people, tests and agents can act while a step is showing).
 */
export function GuidedTour() {
  const { t } = useI18n();
  const studio = useStudio();
  const { tourStep, setTourStep, busyLabel, pushToast } = studio;
  const active = tourStep !== null && Boolean(studio.structure);
  const stepIndex = Math.min(tourStep ?? 0, STEPS.length - 1);
  const step = STEPS[stepIndex];
  const cardRef = useRef<HTMLElement | null>(null);
  const layout = useTourLayout(active ? step.targets : null, cardRef);

  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !document.querySelector('[role="dialog"]')) setTourStep(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [active, setTourStep]);

  if (!active || tourStep === null) return null;
  const isLast = tourStep >= STEPS.length - 1;
  const hole = layout?.hole ?? null;

  return (
    <div className={styles.tourLayer}>
      {hole && !layout?.dialogOpen && (
        <div
          className={styles.tourHole}
          style={{ top: hole.top, left: hole.left, width: hole.width, height: hole.height }}
          aria-hidden="true"
        />
      )}
      <section
        ref={cardRef}
        className={styles.tourCard}
        data-placement={layout?.placement ?? 'inside'}
        style={{
          top: layout?.card.top ?? -9999,
          left: layout?.card.left ?? -9999,
          ['--tour-arrow' as string]: `${layout?.arrow ?? 0}px`,
        }}
        aria-label={t('tour.label')}
        aria-live="polite"
        data-testid="tour-bar"
        data-quire-tour-step={tourStep + 1}
      >
        <div className={styles.tourCardHead}>
          <span className={styles.tourEyebrow}>
            <GraduationCap size={14} aria-hidden="true" />
            {t('tour.stepOf', { step: tourStep + 1, total: STEPS.length })}
          </span>
          <span className={styles.tourDots} aria-hidden="true">
            {STEPS.map((_, i) => (
              <span
                key={i}
                className={`${styles.tourDot} ${
                  i < tourStep ? styles.tourDotDone : i === tourStep ? styles.tourDotCurrent : ''
                }`}
              />
            ))}
          </span>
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
          {t(step.title)}
        </h2>
        <p className={styles.tourBody}>{t(step.body)}</p>
        <div className={styles.tourActions}>
          {step.actions.map((action, i) => (
            <QButton
              key={action.testId}
              variant={i === 0 ? 'primary' : 'secondary'}
              size="sm"
              disabled={Boolean(busyLabel)}
              testId={action.testId}
              onClick={() => action.run(studio)}
            >
              {t(action.label)}
            </QButton>
          ))}
        </div>
        <div className={styles.tourNav}>
          {tourStep > 0 ? (
            <QButton
              variant="ghost"
              size="sm"
              icon={<ArrowLeft />}
              testId="tour-prev"
              onClick={() => setTourStep(tourStep - 1)}
            >
              {t('tour.prev')}
            </QButton>
          ) : (
            <span />
          )}
          <QButton
            variant="secondary"
            size="sm"
            icon={isLast ? undefined : <ChevronRight />}
            testId="tour-next"
            onClick={() => {
              if (isLast) {
                setTourStep(null);
                pushToast('ok', t('tour.done'));
              } else {
                setTourStep(tourStep + 1);
              }
            }}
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
  const { tutorialConfirmOpen, setTutorialConfirmOpen, startTutorial } = useStudio();
  return (
    <QDialog
      open={tutorialConfirmOpen}
      onOpenChange={setTutorialConfirmOpen}
      title={t('tour.confirmTitle')}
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
