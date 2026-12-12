import { useEffect, useRef, useState } from 'react';
import { type StudioStore, useStudioShallow } from '@/state/studioStore';
import {
  dialogExitButton,
  scrollElementIntoContainer,
  useTopLayer,
  useTrackedRect,
} from '@/ui';
import { topModalDialog } from './dialogPresence';
import type { TutorialSlice } from './steps';
import { useTutorial } from './TutorialRuntime';
import { RingFrame } from './tutorialView';

function ringSlice(s: StudioStore): TutorialSlice {
  return {
    structure: s.structure,
    activeSpreadPage: s.activeSpreadPage,
    previewSpreadPage: s.previewSpreadPage,
    canvasView: s.canvasView,
    activeChapter: s.activeChapter,
    textDrafts: s.textDrafts,
    smartTypographyCount: s.smartTypographyCount,
    rightToolPanel: s.rightToolPanel,
    ribbonTab: s.ribbonTab,
    ribbonSheetOpen: s.ribbonSheetOpen,
    activeModal: s.activeModal,
    volumeSettings: s.volumeSettings,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    typographyPending: s.typographyPending,
    inspectorOpen: s.inspectorOpen,
    inspectorOpenSections: s.inspectorOpenSections,
    imposedOutput: s.imposedOutput,
    exportPreflight: s.exportPreflight,
    exportedImposedPdfCount: s.exportedImposedPdfCount,
  };
}

function shownAndEnabled(el: Element): el is HTMLElement {
  if (!(el instanceof HTMLElement) || el.matches(':disabled, [aria-disabled="true"]')) return false;
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return false;
  return typeof el.checkVisibility !== 'function' || el.checkVisibility({ visibilityProperty: true });
}

/** The open modal as the ring sees it. */
export interface RingModal<E> {
  contains: (el: E) => boolean;
  /** A confirmation (`data-q-confirm`) or an alert dialog. */
  confirmation: boolean;
  /** The control that leaves the modal. */
  exit: () => E | null;
}

/**
 * Where the ring goes. A target behind an open modal cannot be touched, so the modal's own exit
 * takes the ring until it closes; a confirmation the row did not ask for gets no ring at all,
 * since its primary button is the destructive or replacing choice.
 */
export function chooseRing<E>(target: E | null, modal: RingModal<E> | null): E | null {
  if (!modal || (target !== null && modal.contains(target))) return target;
  return modal.confirmation ? null : modal.exit();
}

function firstShown(testIds: readonly string[]): HTMLElement | null {
  for (const id of testIds) {
    for (const el of document.querySelectorAll(`[data-testid="${CSS.escape(id)}"]`)) {
      if (shownAndEnabled(el)) return el;
    }
  }
  return null;
}

/** The first shown, enabled control among `testIds`, placed by `chooseRing`. */
export function resolveRingTarget(testIds: readonly string[]): HTMLElement | null {
  const dialog = topModalDialog();
  return chooseRing(
    firstShown(testIds),
    dialog && {
      contains: (el) => dialog.contains(el),
      confirmation: dialog.matches('[role="alertdialog"], [data-q-confirm="true"]'),
      exit: () => dialogExitButton(dialog),
    },
  );
}

/** Splits a CSS box-shadow value at top-level commas (outside rgb()/color-mix() parens). */
export function splitShadowLayers(shadow: string): string[] {
  const trimmed = shadow.trim();
  if (!trimmed || trimmed === 'none') return [];
  const layers: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === '(') depth += 1;
    else if (ch === ')') depth = Math.max(0, depth - 1);
    else if (ch === ',' && depth === 0) {
      layers.push(trimmed.slice(start, i).trim());
      start = i + 1;
    }
  }
  layers.push(trimmed.slice(start).trim());
  return layers.filter(Boolean);
}

/** True when a focused tutorial target itself paints a visible outward Halo focus shadow. */
export function hasOutwardFocusHalo(el: Element | null): boolean {
  if (!el || !el.isConnected) return false;
  const focusEl = el.matches(':focus-visible') ? el : el.querySelector(':focus-visible');
  if (!focusEl) return false;
  // Inspect the actual focused element's shadow; ignore plain elevation shadows with non-zero offsets.
  const shadow = getComputedStyle(focusEl).boxShadow;
  const layers = splitShadowLayers(shadow);
  return layers.some(
    (layer) =>
      !/\binset\b/i.test(layer) &&
      !/rgba\(\s*0,\s*0,\s*0,\s*0\s*\)|transparent/i.test(layer) &&
      /\b0px\s+0px\s+\d+(?:\.\d+)?px\s+[1-9]\d*(?:\.\d+)?px/.test(layer),
  );
}

/**
 * Rings the control the current row asks for. It has no content, takes no clicks, and sits in
 * the top layer, so it shows on controls inside dialogs and full-screen sheets too.
 */
export function TutorialRing() {
  const { step, state, ringOn, phone, arrivalKey } = useTutorial();
  const slice = useStudioShallow(ringSlice);
  const row = ringOn && step ? (step.rows[state.latched] ?? null) : null;
  const testIds = row ? row.ring(slice, { phone }) : [];
  const key = row && testIds.length > 0 ? `${arrivalKey}:${row.id}:${testIds.join(' ')}` : null;
  const ringRef = useRef<HTMLDivElement | null>(null);
  const targetRef = useRef<Element | null>(null);
  const [focusOutside, setFocusOutside] = useState(false);
  // The ring keeps its target scrolled into view inside its own scroller (a dialog that opens
  // may reset its scroll after the first measure) until the learner wheels, touches, clicks or
  // types; from then on the learner owns the scroll for this row.
  const ownedRef = useRef<string | null>(null);
  useEffect(() => {
    if (key === null) {
      targetRef.current = null;
      return;
    }
    const own = () => {
      ownedRef.current = key;
    };
    const syncFocus = () => {
      setFocusOutside(hasOutwardFocusHalo(targetRef.current));
    };
    const events = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    for (const type of events) window.addEventListener(type, own, { capture: true, passive: true });
    const focusEvents = ['focusin', 'focusout', 'keydown', 'pointerdown'] as const;
    for (const type of focusEvents) window.addEventListener(type, syncFocus, { capture: true, passive: true });
    return () => {
      for (const type of events) window.removeEventListener(type, own, { capture: true });
      for (const type of focusEvents) window.removeEventListener(type, syncFocus, { capture: true });
    };
  }, [key]);
  const box = useTrackedRect(
    key,
    () => {
      const target = resolveRingTarget(testIds);
      targetRef.current = target;
      return target;
    },
    {
      ignore: ringRef,
      onResolve: (el) => {
        targetRef.current = el;
        setFocusOutside(hasOutwardFocusHalo(el));
        if (ownedRef.current !== key) scrollElementIntoContainer(el, { block: 'center', inline: 'nearest' });
      },
    },
  );
  useTopLayer(ringRef, box !== null, 1);
  return box ? <RingFrame ref={ringRef} box={box} focusOutside={focusOutside} /> : null;
}
