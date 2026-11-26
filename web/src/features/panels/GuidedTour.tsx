import { ArrowLeft, Check, ChevronRight, GraduationCap, X } from '@/ui/icons';
import { type ReactNode, type RefObject, useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { type MessageKey, useI18n } from '@/i18n';
import { TUTORIAL_STEP_COUNT, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, useTopLayer } from '@/ui';
import styles from '@/components/studio.module.css';

type Studio = ReturnType<typeof useStudio>;

interface StepHelper {
  label: MessageKey;
  testId: string;
  run: (studio: Studio) => Promise<unknown> | void;
}

interface ResolvedStep {
  title: MessageKey;
  body: MessageKey;
  /** CSS selector(s) for the exact clickable control to ring (first visible wins). */
  selectors: string[];
  /** Quiet fallback shortcut(s) inside the card if the user wants a direct jump. */
  helpers: StepHelper[];
  /** Optional compact checklist for multi-part steps. */
  checks?: Array<{ label: MessageKey; done: boolean }>;
  /** True when the user has completed this step via the real UI (or helper). */
  done: boolean;
  /** Auto-advance once when transitioning from not-done -> done while on this step. */
  autoAdvance?: boolean;
}

function firstChapterId(studio: Studio): number | null {
  return studio.structure?.volumes[0]?.first_node ?? studio.structure?.tree[0]?.id ?? null;
}

function draftChapterId(studio: Studio): number | null {
  const tree = studio.structure?.tree ?? [];
  const found = tree.find((n) => /\(draft\)/i.test(n.title));
  return found?.id ?? tree[tree.length - 1]?.id ?? null;
}

/** Switches tabs/views when revisiting a step via Back so its highlighted control is visible. */
function focusStepContext(stepIndex: number, studio: Studio, markerRemoved: boolean): void {
  switch (stepIndex) {
    case 0:
      studio.setCanvasView('spread');
      break;
    case 1:
      studio.setRibbonTab('edit');
      if (!markerRemoved) studio.setCanvasView('edit');
      break;
    case 2:
      studio.setRibbonTab('structure');
      break;
    case 3:
      studio.setRibbonTab('typeset');
      break;
    case 4:
      break;
    case 5:
      studio.setRibbonTab('edit');
      break;
    case 6:
      studio.setRibbonTab('impose');
      if (studio.imposedOutput) studio.setCanvasView('imposed');
      break;
    case 7:
      studio.setRibbonTab('file');
      break;
    default:
      break;
  }
}

function resolveStep(
  stepIndex: number,
  studio: Studio,
  flags: { markerRemoved: boolean; sawImages: boolean; renameDialogOpen: boolean },
): ResolvedStep {
  switch (stepIndex) {
    // 1. Leaf spreads
    case 0: {
      const turned = studio.previewSpreadPage > 1 || studio.activeSpreadPage > 1;
      return {
        title: 'tour.step1.title',
        body: 'tour.step1.body',
        selectors: ['[data-testid="btn-next-spread"]', '[data-testid="btn-prev-spread"]'],
        helpers: turned
          ? []
          : [
              {
                label: 'tour.step1.helper',
                testId: 'tour-action-turn-page',
                run: (s) => {
                  s.setCanvasView('spread');
                  s.turnSpread('next');
                },
              },
            ],
        done: turned,
        autoAdvance: true,
      };
    }

    // 2. Edit text & Smart Typography
    case 1: {
      const removed = flags.markerRemoved;
      const curled = studio.smartTypographyCount > 0;
      const inEdit = studio.canvasView === 'edit';

      let body: MessageKey = 'tour.step2.bodySwitch';
      let selectors: string[] = ['[data-testid="view-mode-edit"]'];
      if (inEdit && !removed) {
        body = 'tour.step2.bodyEdit';
        selectors = ['[data-testid^="save-block-"]', '[data-testid^="block-card-"]'];
      } else if (removed && !curled) {
        body = 'tour.step2.bodyQuotes';
        selectors =
          studio.rightToolPanel === 'smart'
            ? ['[data-testid="btn-smart-apply"]']
            : studio.ribbonTab === 'edit'
              ? ['[data-testid="ribbon-smart-typography"]']
              : ['[data-testid="ribbon-tab-edit"]'];
      } else if (removed && curled) {
        body = 'tour.step2.bodyQuotes';
        selectors =
          studio.ribbonTab === 'edit'
            ? ['[data-testid="ribbon-smart-typography"]', '[data-testid="view-mode-edit"]']
            : ['[data-testid="ribbon-tab-edit"]'];
      }

      const helpers: StepHelper[] = [];
      if (!removed) {
        helpers.push({
          label: 'tour.step2.helperFix',
          testId: 'tour-action-fix-typo',
          run: async (s) => {
            s.setRibbonTab('edit');
            const first = firstChapterId(s);
            if (first !== null) await s.selectNode(first, true);
            await s.replaceText({
              find: 'REMOVE ME ',
              replace: '',
              caseSensitive: true,
              dryRun: false,
              includeTitles: false,
            });
          },
        });
      }
      if (!curled) {
        helpers.push({
          label: 'tour.step2.helperQuotes',
          testId: 'tour-action-smart-quotes',
          run: (s) => s.applySmartTypography({ dryRun: false }),
        });
      }

      return {
        title: 'tour.step2.title',
        body,
        selectors,
        helpers,
        checks: [
          { label: 'tour.step2.checkRemove', done: removed },
          { label: 'tour.step2.checkQuotes', done: curled },
        ],
        done: removed && curled,
        autoAdvance: true,
      };
    }

    // 3. Structure: rename draft chapter (also introduces grouping & volume splits)
    case 2: {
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

      return {
        title: 'tour.step3.title',
        body,
        selectors,
        helpers: renamed
          ? []
          : [
              {
                label: 'tour.step3.helper',
                testId: 'tour-action-rename',
                run: async (s) => {
                  s.setRibbonTab('structure');
                  const target = draftChapterId(s);
                  if (target !== null) {
                    await s.selectNode(target, false);
                    await s.updateNode(target, 'Chapter III: Up the Tree');
                  }
                },
              },
            ],
        done: renamed,
        autoAdvance: true,
      };
    }

    // 4. Typeset: Book Options (page numbers, headers, drop caps) & Compile
    case 3: {
      const checkedOpts = studio.sawBookOptions && !studio.bookOptionsOpen;
      const compiled = studio.compileState === 'ready' && studio.diagnostics !== null;
      const onTypeset = studio.ribbonTab === 'typeset';

      let body: MessageKey = 'tour.step4.bodyTab';
      let selectors: string[] = ['[data-testid="ribbon-tab-typeset"]'];
      if (studio.bookOptionsOpen) {
        body = 'tour.step4.bodyOptionsOpen';
        selectors = [];
      } else if (onTypeset && !checkedOpts) {
        body = 'tour.step4.bodyOptions';
        selectors = ['[data-testid="btn-more-typeset-options"]'];
      } else if (onTypeset && !compiled) {
        body = 'tour.step4.bodyCompile';
        selectors = ['[data-testid="ribbon-compile-book"]'];
      } else if (onTypeset && compiled) {
        body = 'tour.step4.bodyCompile';
        selectors = ['[data-testid="btn-more-typeset-options"]', '[data-testid="ribbon-compile-book"]'];
      }

      const helpers: StepHelper[] = [];
      if (!studio.sawBookOptions) {
        helpers.push({
          label: 'tour.step4.helperOptions',
          testId: 'tour-action-book-options',
          run: (s) => {
            s.setRibbonTab('typeset');
            s.setBookOptionsOpen(true);
          },
        });
      }
      if (!compiled) {
        helpers.push({
          label: 'tour.step4.helperCompile',
          testId: 'tour-action-compile',
          run: (s) => s.compileActiveVolume(),
        });
      }

      return {
        title: 'tour.step4.title',
        body,
        selectors,
        helpers,
        checks: [
          { label: 'tour.step4.checkOptions', done: studio.sawBookOptions },
          { label: 'tour.step4.checkCompile', done: compiled },
        ],
        done: studio.sawBookOptions && compiled && !studio.bookOptionsOpen,
        autoAdvance: true,
      };
    }

    // 5. Craft Inspector
    case 4: {
      const opened = studio.inspectorOpen;
      return {
        title: 'tour.step5.title',
        body: 'tour.step5.body',
        selectors: ['[data-testid="status-inspector-toggle"]'],
        helpers: opened
          ? []
          : [
              {
                label: 'tour.step5.helper',
                testId: 'tour-action-inspector',
                run: async (s) => {
                  if (!s.diagnostics) await s.compileActiveVolume();
                  s.setInspectorTab('images');
                  s.setInspectorOpen(true);
                },
              },
            ],
        done: opened,
        autoAdvance: true,
      };
    }

    // 6. Illustrations Studio
    case 5: {
      const modalOpen = studio.imagesModalOpen;
      const done = flags.sawImages && !modalOpen;
      const onEdit = studio.ribbonTab === 'edit';
      return {
        title: 'tour.step6.title',
        body: modalOpen
          ? 'tour.step6.bodyOpen'
          : onEdit
            ? 'tour.step6.body'
            : 'tour.step6.bodyTab',
        selectors: modalOpen
          ? []
          : onEdit
            ? ['[data-testid="ribbon-open-images"]']
            : ['[data-testid="ribbon-tab-edit"]'],
        helpers:
          modalOpen || done
            ? []
            : [
                {
                  label: 'tour.step6.helper',
                  testId: 'tour-action-images',
                  run: (s) => {
                    s.setRibbonTab('edit');
                    s.setImagesModalOpen(true);
                  },
                },
              ],
        done,
        autoAdvance: true,
      };
    }

    // 7. Impose & Signature Map
    case 6: {
      const imposed = studio.imposedOutput !== null;
      const onImpose = studio.ribbonTab === 'impose';
      return {
        title: 'tour.step7.title',
        body: imposed
          ? 'tour.step7.bodyDone'
          : onImpose
            ? 'tour.step7.body'
            : 'tour.step7.bodyTab',
        selectors: imposed
          ? ['[data-testid="sig-map-blank-placement"]', '[data-testid="signature-plan-strip"]']
          : onImpose
            ? ['[data-testid="ribbon-impose-view"]', '[data-testid="btn-impose-from-canvas"]']
            : ['[data-testid="ribbon-tab-impose"]'],
        helpers: imposed
          ? []
          : [
              {
                label: 'tour.step7.helper',
                testId: 'tour-action-impose',
                run: (s) => {
                  s.setInspectorOpen(false);
                  s.setRibbonTab('impose');
                  return s.imposeActiveVolume(false);
                },
              },
            ],
        done: imposed,
        autoAdvance: false,
      };
    }

    // 8. Save & Export (File tab)
    case 7: {
      const onFile = studio.ribbonTab === 'file';
      return {
        title: 'tour.step8.title',
        body: onFile ? 'tour.step8.body' : 'tour.step8.bodyTab',
        selectors: onFile
          ? ['[data-testid="ribbon-export-archive"]']
          : ['[data-testid="ribbon-tab-file"]'],
        helpers: onFile
          ? []
          : [
              {
                label: 'tour.step8.helper',
                testId: 'tour-action-file-tab',
                run: (s) => s.setRibbonTab('file'),
              },
            ],
        done: onFile,
        autoAdvance: false,
      };
    }

    // 9. Quick Find (Ctrl+K)
    default: {
      return {
        title: 'tour.step9.title',
        body: 'tour.step9.body',
        selectors: ['[data-testid="btn-command-palette"]'],
        helpers: [
          {
            label: 'tour.step9.helper',
            testId: 'tour-action-palette',
            run: (s) => s.setCommandPaletteOpen(true),
          },
        ],
        done: true,
        autoAdvance: false,
      };
    }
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
  compactDialog: boolean;
}

const GAP = 14;
const MARGIN = 14;
const RING_PAD = 4;

function sameLayout(a: Layout | null, b: Layout): boolean {
  return (
    a !== null &&
    a.placement === b.placement &&
    a.arrow === b.arrow &&
    a.compactDialog === b.compactDialog &&
    a.card.top === b.card.top &&
    a.card.left === b.card.left &&
    JSON.stringify(a.ring) === JSON.stringify(b.ring)
  );
}

/** Places the callout beside the highlighted control while staying strictly off dialogs, side rails, and the central sheet canvas. */
function computeLayout(
  target: DOMRect | null,
  cardW: number,
  cardH: number,
  dialogRect: DOMRect | null,
  rightPanelRect: DOMRect | null,
  preferSideDock: boolean,
): Layout {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const maxRight = rightPanelRect ? Math.max(cardW + MARGIN * 2, rightPanelRect.left - GAP) : vw - MARGIN;
  const clampX = (x: number) =>
    Math.round(Math.min(Math.max(MARGIN, x), Math.max(MARGIN, maxRight - cardW)));
  const clampY = (y: number) => Math.round(Math.min(Math.max(MARGIN, y), vh - cardH - MARGIN));

  if (dialogRect) {
    // Small/medium dialogs: sit completely outside to the right if full clearance exists.
    if (dialogRect.right + GAP + cardW + MARGIN <= vw) {
      return {
        ring: null,
        card: { top: clampY(vh - cardH - 38), left: Math.round(vw - cardW - MARGIN) },
        placement: 'corner',
        arrow: 0,
        compactDialog: false,
      };
    }
    // Large (xl) dialogs: collapse into a sleek top bar centered above the dialog header
    // so ZERO dialog fields, switches, sliders, or footer buttons are ever covered.
    const barW = Math.min(620, vw - 28);
    return {
      ring: null,
      card: {
        top: 6,
        left: Math.round(Math.max(14, (vw - barW) / 2)),
      },
      placement: 'corner',
      arrow: 0,
      compactDialog: true,
    };
  }

  if (!target) {
    return {
      ring: null,
      card: {
        top: clampY(vh - cardH - 38),
        left: clampX(maxRight - cardW),
      },
      placement: 'corner',
      arrow: 0,
      compactDialog: false,
    };
  }

  const ringLeft = Math.max(2, target.left - RING_PAD);
  const ringTop = Math.max(2, target.top - RING_PAD);
  const ring = {
    top: Math.round(ringTop),
    left: Math.round(ringLeft),
    width: Math.round(Math.min(vw - 2, target.right + RING_PAD) - ringLeft),
    height: Math.round(Math.min(vh - 2, target.bottom + RING_PAD) - ringTop),
  };

  // For wide manuscript blocks or sheets-view map controls, dock neatly on the bottom-left
  // (over the sidebar) so the central manuscript / imposed sheet canvas and right diff rail stay clear.
  if (preferSideDock || target.width > 420) {
    return {
      ring,
      card: {
        top: clampY(vh - cardH - 42),
        left: MARGIN,
      },
      placement: 'corner',
      arrow: 0,
      compactDialog: false,
    };
  }

  // If a right-side tool panel (Smart Typography / Find) is open and the target is inside it,
  // place the tour card cleanly to the LEFT of that panel so diff cards stay 100% clickable.
  if (rightPanelRect && target.left >= rightPanelRect.left - 12) {
    const left = Math.round(Math.max(MARGIN, rightPanelRect.left - GAP - cardW));
    const top = clampY(target.top + target.height / 2 - cardH / 2);
    return {
      ring,
      card: { top, left },
      placement: 'left',
      arrow: Math.round(Math.min(Math.max(20, target.top + target.height / 2 - top), cardH - 20)),
      compactDialog: false,
    };
  }

  const cx = target.left + target.width / 2;
  const cy = target.top + target.height / 2;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), cardW - 20));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), cardH - 20));

  const preferAbove = cy > vh * 0.55;
  if (preferAbove && target.top - GAP - cardH - MARGIN >= 0) {
    const left = clampX(cx - cardW / 2);
    return { ring, card: { top: Math.round(target.top - GAP - cardH), left }, placement: 'above', arrow: arrowX(left), compactDialog: false };
  }
  if (target.bottom + GAP + cardH + MARGIN <= vh) {
    const left = clampX(cx - cardW / 2);
    return { ring, card: { top: Math.round(target.bottom + GAP), left }, placement: 'below', arrow: arrowX(left), compactDialog: false };
  }
  if (target.top - GAP - cardH - MARGIN >= 0) {
    const left = clampX(cx - cardW / 2);
    return { ring, card: { top: Math.round(target.top - GAP - cardH), left }, placement: 'above', arrow: arrowX(left), compactDialog: false };
  }
  if (target.right + GAP + cardW <= maxRight) {
    const top = clampY(cy - cardH / 2);
    return { ring, card: { top, left: Math.round(target.right + GAP) }, placement: 'right', arrow: arrowY(top), compactDialog: false };
  }
  if (target.left - GAP - cardW - MARGIN >= 0) {
    const top = clampY(cy - cardH / 2);
    return { ring, card: { top, left: Math.round(target.left - GAP - cardW) }, placement: 'left', arrow: arrowY(top), compactDialog: false };
  }
  return {
    ring,
    card: { top: clampY(vh - cardH - 38), left: MARGIN },
    placement: 'corner',
    arrow: 0,
    compactDialog: false,
  };
}

function useTourLayout(
  selectorsKey: string,
  cardRef: RefObject<HTMLElement | null>,
  preferSideDock: boolean,
) {
  const [layout, setLayout] = useState<Layout | null>(null);
  const [renameDialogOpen, setRenameDialogOpen] = useState(false);
  useEffect(() => {
    if (!selectorsKey) return;
    const selectors = selectorsKey.split('\n').filter(Boolean);
    let frame = 0;
    let last: Layout | null = null;
    let lastRename = false;
    const tick = () => {
      let rect: DOMRect | null = null;
      for (const sel of selectors) {
        const el = document.querySelector(sel);
        const r = el?.getBoundingClientRect();
        if (r && r.width > 0 && r.height > 0) {
          rect = r;
          break;
        }
      }
      const card = cardRef.current;
      const dialogEl = document.querySelector('[role="dialog"]');
      const dialogRect = dialogEl?.getBoundingClientRect() ?? null;
      const rightPanelEl = document.querySelector(
        '[data-testid="smart-typography-dialog"], [data-testid="find-replace-dialog"]',
      );
      const rightPanelRect = rightPanelEl?.getBoundingClientRect() ?? null;
      const renameOpen = Boolean(document.querySelector('[data-testid="rename-node-dialog"]'));
      if (renameOpen !== lastRename) {
        lastRename = renameOpen;
        setRenameDialogOpen(renameOpen);
      }
      const next = computeLayout(
        rect,
        card?.offsetWidth ?? 344,
        card?.offsetHeight ?? 160,
        dialogRect && dialogRect.width > 0 ? dialogRect : null,
        rightPanelRect && rightPanelRect.width > 0 ? rightPanelRect : null,
        preferSideDock,
      );
      if (!sameLayout(last, next)) {
        last = next;
        setLayout(next);
      }
      frame = window.requestAnimationFrame(tick);
    };
    frame = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frame);
  }, [selectorsKey, cardRef, preferSideDock]);
  return { layout, renameDialogOpen };
}

/**
 * Guided Tour: promotes into the browser's Top Layer above modal backdrops (never blurred),
 * rings only the exact clickable control, auto-advances ONLY when a step transitions
 * incomplete → complete while active (never skips pre-completed steps or bounces on Back),
 * and navigates back to the relevant tab/view when stepping backward.
 */
export function GuidedTour() {
  const { t } = useI18n();
  const studio = useStudio();
  const {
    tourStep,
    tourRunId,
    setTourStep,
    busyLabel,
    pushToast,
    activeChapter,
    imagesModalOpen,
    inspectorOpen,
    setInspectorTab,
    diagnostics,
  } = studio;
  const active = tourStep !== null && Boolean(studio.structure) && !studio.isPdfProject;
  const stepIndex = Math.min(tourStep ?? 0, TUTORIAL_STEP_COUNT - 1);
  const layerRef = useRef<HTMLDivElement | null>(null);
  const cardRef = useRef<HTMLElement | null>(null);
  useTopLayer(layerRef, active, 1);

  const firstId = firstChapterId(studio);
  const firstBlockText =
    activeChapter && firstId !== null && activeChapter.node_id === firstId
      ? (activeChapter.blocks[0]?.text ?? null)
      : null;

  const [sawImages, setSawImages] = useState(false);
  const [markerRemoved, setMarkerRemoved] = useState(false);

  // Track which steps already auto-advanced AND which steps were already done on arrival.
  const autoAdvancedRef = useRef<Set<number>>(new Set());
  const armedStepRef = useRef<{ runId: number; step: number; readyToAdvance: boolean } | null>(null);

  useEffect(() => {
    if (tourStep === null) {
      autoAdvancedRef.current.clear();
      armedStepRef.current = null;
    }
  }, [tourStep]);

  useEffect(() => {
    autoAdvancedRef.current.clear();
    armedStepRef.current = null;
    const id = window.setTimeout(() => {
      setSawImages(false);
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
    if (active && stepIndex === 5 && imagesModalOpen && !sawImages) {
      const id = window.setTimeout(() => setSawImages(true), 0);
      return () => window.clearTimeout(id);
    }
  }, [active, stepIndex, imagesModalOpen, sawImages]);

  useEffect(() => {
    if (active && stepIndex === 4 && inspectorOpen && (diagnostics?.image_warnings.length ?? 0) > 0) {
      setInspectorTab('images');
    }
  }, [active, stepIndex, inspectorOpen, diagnostics?.image_warnings.length, setInspectorTab]);

  const preferSideDock = stepIndex === 6 && studio.imposedOutput !== null;
  // Pass temporary selectors key via state-free layout hook; compute resolved with live renameDialogOpen.
  const preResolved = resolveStep(stepIndex, studio, {
    markerRemoved,
    sawImages,
    renameDialogOpen: false,
  });
  const selectorsKey = active ? preResolved.selectors.join('\n') || '__corner__' : '';
  const { layout, renameDialogOpen } = useTourLayout(selectorsKey, cardRef, preferSideDock);
  const resolved = renameDialogOpen
    ? resolveStep(stepIndex, studio, { markerRemoved, sawImages, renameDialogOpen })
    : preResolved;

  // Only arm auto-advance when arriving at a step that is NOT already complete!
  // This prevents cascading auto-skips if a user already opened Inspector or renamed earlier.
  useEffect(() => {
    if (!active || tourStep === null) return;
    const cur = armedStepRef.current;
    if (!cur || cur.runId !== tourRunId || cur.step !== tourStep) {
      armedStepRef.current = {
        runId: tourRunId,
        step: tourStep,
        readyToAdvance: !resolved.done,
      };
      return;
    }
    if (!cur.readyToAdvance || !resolved.done || !resolved.autoAdvance) return;
    if (tourStep >= TUTORIAL_STEP_COUNT - 1) return;
    if (autoAdvancedRef.current.has(tourStep)) return;

    const id = window.setTimeout(() => {
      autoAdvancedRef.current.add(tourStep);
      setTourStep(tourStep + 1);
    }, 750);
    return () => window.clearTimeout(id);
  }, [active, tourRunId, tourStep, resolved.done, resolved.autoAdvance, setTourStep]);

  useEffect(() => {
    if (!active) return;
    // Run in capture phase so we observe any open modal/dialog BEFORE its own Escape handler
    // unmounts `[role="dialog"]` — pressing Escape closes only the open dialog, never the tour.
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
  const isLast = tourStep >= TUTORIAL_STEP_COUNT - 1;
  const ring = layout?.ring ?? null;

  return createPortal(
    <div ref={layerRef} className={styles.tourLayer}>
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
        data-compact-dialog={layout?.compactDialog ? 'true' : undefined}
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
            {t('tour.stepOf', { step: tourStep + 1, total: TUTORIAL_STEP_COUNT })}
          </span>
          <span className={styles.tourDots} aria-hidden="true">
            {Array.from({ length: TUTORIAL_STEP_COUNT }, (_, i) => (
              <span
                key={i}
                className={`${styles.tourDot} ${
                  i < tourStep ? styles.tourDotDone : i === tourStep ? styles.tourDotCurrent : ''
                }`}
              />
            ))}
          </span>
          {resolved.done && <QBadge tone="ok">{t('tour.doneBadge')}</QBadge>}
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
        <p className={styles.tourBody}>{t(resolved.body)}</p>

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
          <div className={styles.ribbonRow}>
            {tourStep > 0 && (
              <QButton
                variant="ghost"
                size="xs"
                icon={<ArrowLeft />}
                ariaLabel={t('tour.prev')}
                title={t('tour.prev')}
                testId="tour-prev"
                onClick={() => {
                  const prevStep = tourStep - 1;
                  focusStepContext(prevStep, studio, markerRemoved);
                  setTourStep(prevStep);
                }}
              />
            )}
            {resolved.helpers.map((helper) => (
              <QButton
                key={helper.testId}
                variant="ghost"
                size="xs"
                disabled={Boolean(busyLabel)}
                testId={helper.testId}
                onClick={() => helper.run(studio)}
              >
                {t(helper.label)}
              </QButton>
            ))}
          </div>

          <QButton
            variant={isLast && resolved.done ? 'primary' : 'secondary'}
            size="xs"
            icon={isLast ? undefined : <ChevronRight />}
            testId="tour-next"
            onClick={() => {
              if (isLast) {
                setTourStep(null);
                pushToast('ok', t('tour.done'));
              } else {
                autoAdvancedRef.current.add(tourStep);
                setTourStep(tourStep + 1);
              }
            }}
          >
            {isLast ? t('tour.finish') : resolved.done ? t('tour.nextReady') : t('tour.next')}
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
