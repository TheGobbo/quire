import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import type { StoreApi } from 'zustand/vanilla';
import { spreadStart } from '@/features/canvas/spreadMath';
import { useNudgePreview } from '@/features/inspector/useNudgePreview';
import { detectVisitorPlatform } from '@/features/panels/visitorPlatform';
import { useI18n } from '@/i18n';
import { type StudioStore, useStudioSelector, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { findNodeSummary, nodeDisplayTitle } from '@/state/structureTree';
import { modalDialogOpen, useCoarsePointer, useMediaQuery, usePhoneLayout } from '@/ui';
import { prefersReducedMotion } from './confetti';
import { confettiSoundOn, preloadConfettiSound, primeConfettiSound, releaseConfettiSound } from './confettiSound';
import { useGuideDialogs } from './dialogPresence';
import { quoteExample } from './editEvidence';
import { lessonResult } from './lessonResults';
import { useParagraphPractice, type ParagraphPractice } from './useParagraphPractice';
import { SAMPLE_MANIFEST, sampleFor, type SampleManifest } from './manifest';
import { settingsKey, StepCheckpoints } from './stepCheckpoints';
import type { WidowOrphanIssue } from '@/client/types';
import { ChangeAnnouncer, ChangeCuesContext, NO_CHANGE_CUES } from './ChangeMarks';
import { type EndingMove, movedEndings, pageToReveal, sameBreaks, shownCues } from './changeCues';
import {
  breakExamples, type ChangeCue, changedEndings, checkRows, type Cue, curledPassage, firstChapterId, instructionFor, type RingEnv, type RingFind,
  type RowProgress, sewingExample, showSewingMarks, STEPS, type TutorialStep,
} from './steps';
import type { Orientation } from './Orientation';
import type { GuideActions, GuideState } from './tutorialView';

/** The one surface the guide shows on, so its controls never appear twice. */
export type GuideSurface = 'rail' | 'pin' | 'strip' | 'phoneDock' | 'none';

export interface GuidePlacement {
  surface: GuideSurface;
  /** The rail sits above a modal backdrop, beside the dialog. */
  lit: boolean;
  /** The strip sits in the top layer at the foot of an open dialog or full-screen sheet. */
  stripLayer: boolean;
  /** The rail folded under a dialog keeps its column, so the page behind does not reflow. */
  railSlot: boolean;
  /** The in-flow strip moved to the top layer keeps its line, for the same reason. */
  stripSpacer: boolean;
  /** Centred dialogs keep clear of the rail. */
  lane: boolean;
}

export interface PlacementInput {
  phone: boolean;
  /** 1121px wide and up: the rail fits beside Edit Review and the text it splits with. */
  roomy: boolean;
  /** 1121px wide and 701px tall and up: dialogs stay centred, so they fit beside the rail. */
  beside: boolean;
  modal: boolean;
  inspectorOpen: boolean;
  shortInspector: boolean;
  editReviewOpen: boolean;
  folded: boolean;
  /** Phone: the block-editor key bar or the peek Return bar owns the bottom slot. */
  bottomBusy: boolean;
  /** Phone: a non-modal bottom sheet (the ribbon tab sheet) rises over the bottom slot. */
  bottomSheet: boolean;
}

const NO_EXTRAS = { lit: false, stripLayer: false, railSlot: false, stripSpacer: false, lane: false };
const HIDDEN: GuidePlacement = { surface: 'none', ...NO_EXTRAS };

/** Where the guide shows for the current window, dialogs and side panels. */
export function placeGuide(p: PlacementInput): GuidePlacement {
  if (p.phone) {
    // A sheet over the bottom slot covers the key bar too, so the strip comes back at its foot.
    if (p.modal || p.bottomSheet) return { surface: 'strip', ...NO_EXTRAS, stripLayer: true };
    if (p.bottomBusy) return { surface: 'none', ...NO_EXTRAS };
    return { surface: p.folded ? 'strip' : 'phoneDock', ...NO_EXTRAS };
  }
  // A stacked inspector needs its full height for the scrollable controls.
  if (p.inspectorOpen && !p.shortInspector) return { surface: 'pin', ...NO_EXTRAS };
  const base = p.inspectorOpen || p.folded || (p.editReviewOpen && !p.roomy) ? 'strip' : 'rail';
  if (!p.modal) return { surface: base, ...NO_EXTRAS, lane: base === 'rail' && p.beside };
  if (base === 'rail' && p.beside) return { surface: 'rail', ...NO_EXTRAS, lit: true, lane: true };
  return {
    surface: 'strip',
    ...NO_EXTRAS,
    stripLayer: true,
    railSlot: base === 'rail',
    stripSpacer: base === 'strip',
  };
}

/** Undo and Redo hold the text write queue even for a settings change with no busy overlay. */
function bookChanging(s: StudioStore): boolean {
  return s.openingProject || s.structuralBusy || s.textRewrite !== null;
}

function canReturnHome(s: StudioStore): boolean {
  return s.tutorialStep === STEPS.length && !bookChanging(s) && !s.pendingReplace &&
    !s.activeModal && s.compileState !== 'compiling' && s.compileState !== 'imposing';
}

function sameVisit(
  s: StudioStore,
  visit: Pick<StudioStore, 'projectGen' | 'tutorialRunId' | 'tutorialStep'>,
): boolean {
  return s.projectGen === visit.projectGen && s.tutorialRunId === visit.tutorialRunId &&
    s.tutorialStep === visit.tutorialStep;
}

/**
 * `isCurrent()` holds while the arrival at step `index` still stands: not cancelled, the same
 * book open, and the same tutorial run still on that step. A starter checks it after each
 * `await`, so a step left mid-compile never imposes or switches views behind the learner.
 */
export function arrivalGuard(store: StoreApi<StudioStore>, index: number) {
  const { projectGen, tutorialRunId } = store.getState();
  const visit = { projectGen, tutorialRunId, tutorialStep: index };
  let cancelled = false;
  return {
    isCurrent: () => !cancelled && sameVisit(store.getState(), visit),
    cancel: () => {
      cancelled = true;
    },
  };
}

interface Arrival extends RowProgress {
  key: string;
  /** The initial snapshot, or the layout just before the last accepted tightening. */
  starter: StudioStore;
  sample: SampleManifest | null;
  /** A direct download can finish the lesson without opening Search. */
  searched: boolean;
  spacing?: 'replay' | 'seen';
  /** Rows already reviewed on this visit, even if fresh proof is pending. */
  reviewedThrough: number;
  /** The isolated lines the learner was shown, kept for the result and its marks after the fix. */
  seenBreaks?: readonly WidowOrphanIssue[];
  /** Change cues the learner hid on this visit, by key. */
  dismissed?: readonly string[];
  /** The step's first visit in this run, or a restart: the book is where the step began. */
  fresh: boolean;
}

// Applying the exercise erases the one difference between the two sample editions.
// Keep positive evidence across lessons, and accept new evidence when Undo restores it.
function visitSample(s: StudioStore, prev: Arrival | null): SampleManifest | null {
  const sameRun = prev?.starter.projectGen === s.projectGen && prev.starter.tutorialRunId === s.tutorialRunId;
  if (sameRun && prev.sample) return prev.sample;
  const first = firstChapterId(s);
  if (s.activeChapter?.node_id !== first) return null;
  const draft = s.textDrafts[`${first}:${SAMPLE_MANIFEST.targets.markerBlock}`];
  return sampleFor(s.activeChapter, draft?.value);
}

// Both editions have the same corrected text and layout. An unknown edition can still
// be checked, but the instructions must not name a phrase that has never been seen.
function evidence({ starter, sample }: Pick<Arrival, 'starter' | 'sample'>) {
  return { starter, manifest: sample ?? SAMPLE_MANIFEST };
}

const NO_ROWS: readonly number[] = [];
const NO_CUES: readonly Cue[] = [];
const NO_CHANGES: readonly ChangeCue[] = [];
const NO_BREAKS: readonly WidowOrphanIssue[] = [];
const NO_KEYS: readonly string[] = [];
const ALL_ROWS = (step: TutorialStep) => ({ latched: step.rows.length, skipped: NO_ROWS });

/** True when every row passes as the step stands, so the arrival finds it done. */
function walksThrough(step: TutorialStep, s: StudioStore): boolean {
  const ctx = evidence({ starter: s, sample: visitSample(s, null) });
  return checkRows(step, { latched: 0, skipped: NO_ROWS }, s, ctx).latched === step.rows.length;
}
const SEARCH_ROWS = STEPS.find((step) => step.id === 'export')!.rows
  .flatMap((row, i) => row.id === 'export.open' || row.id === 'export.chooseCommand' ? [i] : []);

/** When a guide button disappears, the next Tab should still start from the guide, even after a click. */
function keepGuideFocus() {
  if (modalDialogOpen()) return;
  window.requestAnimationFrame(() => {
    if (document.activeElement !== document.body || modalDialogOpen()) return;
    const target =
      document.querySelector<HTMLElement>('[data-tutorial-title]') ??
      document.querySelector<HTMLElement>('[data-tutorial-target="expand"]') ??
      document.querySelector<HTMLElement>('[data-testid="btn-tutorial"]') ??
      document.querySelector<HTMLElement>('[data-testid^="ribbon-tab-"][aria-selected="true"]');
    target?.focus({ preventScroll: true });
  });
}

export interface TutorialRuntime {
  active: boolean;
  /** Current step index; `STEPS.length` is the finish card. */
  index: number;
  step: TutorialStep | null;
  /** The step's starter is still putting the studio in place. */
  starting: boolean;
  /** Identity of this visit to this step; ring and checks start over when it changes. */
  arrivalKey: string;
  phone: boolean;
  placement: GuidePlacement;
  setShortInspector: (short: boolean) => void;
  expanded: boolean;
  /** Ring the control to touch next. */
  ringOn: boolean;
  /** The current task's cues, in order of preference, and what they were read with. */
  cues: readonly Cue[];
  ringEnv: RingEnv;
  /** The ring tells which control it found, so the guide names it. */
  onRingFound: (found: RingFind) => void;
  orientation: Orientation;
  nextCue: boolean;
  locate: number;
  practice: ParagraphPractice;
  returnToSheet: boolean;
  onSpacingApplied?: (before: StudioStore) => void;
  spacingChapters?: readonly number[];
  onTuneOverride?: (nodeId: number) => void;
  state: GuideState;
  actions: GuideActions;
  /** Strip Expand: unfolds the dock when only a fold hid it, else raises the guide as a sheet. */
  expand: () => void;
  /** Fold the dock down to the strip. */
  fold: () => void;
  /** Identity of the finish celebration while it plays, else null. */
  burst: number | null;
  endBurst: () => void;
  /** Called by lazy tutorial surfaces after mounting so pending step/fold focus lands once ready. */
  notifySurfaceMount: () => void;
}

const TutorialContext = createContext<TutorialRuntime | null>(null);

/** The Inspector is also used outside a guided Studio. */
export function useTutorialSpacing() {
  const guide = useContext(TutorialContext);
  return {
    changedChapters: guide?.spacingChapters,
    onSpacingApplied: guide?.onSpacingApplied,
    onTuneOverride: guide?.onTuneOverride,
  };
}

export function useTutorial(): TutorialRuntime {
  const ctx = useContext(TutorialContext);
  if (!ctx) throw new Error('useTutorial must be used inside TutorialProvider');
  return ctx;
}

/**
 * Runs the open tutorial: each step's starter on arrival, the row checks against the store, the
 * guide's placement, and Escape. Mounted once around the studio shell.
 */
export function TutorialProvider({ children }: { children: ReactNode }) {
  const store = useStudioStoreApi();
  const { t } = useI18n();
  const {
    tutorialStep,
    tutorialRunId,
    changingBook,
    hasBook,
    isPdfProject,
    inspectorOpen,
    editReviewOpen,
    phoneKeyBarActive,
    peekActive,
    findKeyboardOpen,
    ribbonSheetOpen,
    setTutorialStep,
    finishTutorial,
    setRibbonSheetOpen,
  } = useStudioShallow((s) => ({
    tutorialStep: s.tutorialStep,
    tutorialRunId: s.tutorialRunId,
    changingBook: s.tutorialStep !== null && bookChanging(s),
    hasBook: s.structure !== null,
    isPdfProject: s.isPdfProject,
    inspectorOpen: s.inspectorOpen,
    editReviewOpen:
      s.capabilities.can_edit_text && s.canvasView === 'edit' && s.rightToolPanel !== null,
    phoneKeyBarActive: s.phoneKeyBarActive,
    peekActive: (s.rightToolPanel !== null && s.editTool.peeking) || s.inspectorPeek !== null,
    findKeyboardOpen: s.phoneFindKeyboardOpen,
    ribbonSheetOpen: s.ribbonSheetOpen,
    setTutorialStep: s.setTutorialStep,
    finishTutorial: s.finishTutorial,
    setRibbonSheetOpen: s.setRibbonSheetOpen,
  }));
  const active = tutorialStep !== null && hasBook && !isPdfProject;
  const index = Math.max(0, Math.min(tutorialStep ?? 0, STEPS.length));
  const step = active ? (STEPS[index] ?? null) : null;

  const phone = usePhoneLayout();
  const coarse = useCoarsePointer();
  const mac = useMemo(() => detectVisitorPlatform()?.startsWith('macos') ?? false, []);
  const roomy = useMediaQuery('(min-width: 1121px)');
  const beside = useMediaQuery('(min-width: 1121px) and (min-height: 701px)');
  const finish = active && index === STEPS.length;
  // Keep the intro and its Cancel button mounted behind their own confirmation.
  const removing = useStudioSelector((s) => active && s.activeModal?.kind === 'tutorialRemove');
  const modal = useGuideDialogs(active && !removing);
  const canLeave = useStudioSelector(canReturnHome);
  const exported = useStudioSelector((s) => finish && s.exportedImposedPdfCount > 0);

  const [shortInspector, setShortInspector] = useState(false);
  const [folded, setFolded] = useState(false);
  const [listOpen, setListOpen] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const placement = active
    ? placeGuide({
        phone,
        roomy,
        beside,
        modal,
        inspectorOpen,
        shortInspector,
        editReviewOpen,
        folded,
        bottomBusy: phone && (phoneKeyBarActive || peekActive || findKeyboardOpen),
        bottomSheet: phone && ribbonSheetOpen,
      })
    : HIDDEN;

  // Each opening of the tutorial is a fresh visit: starters run again and the guide unfolds. A
  // new step or surface closes the step list and the raised sheet.
  // Arriving at the finish card from a step celebrates, unless motion is reduced.
  const [openCount, setOpenCount] = useState(0);
  const [burst, setBurst] = useState<number | null>(null);
  // A fresh run starts with a short orientation. Back, jumping and reopening the guide
  // within a run must never take the learner through it again.
  const [opening, setOpening] = useState<Orientation>(active && index === 0 ? 'intro' : null);
  const [locate, setLocate] = useState(0);
  const [seen, setSeen] = useState({ active, index, surface: placement.surface, tutorialRunId });
  if (seen.active !== active || seen.index !== index || seen.surface !== placement.surface || seen.tutorialRunId !== tutorialRunId) {
    setSeen({ active, index, surface: placement.surface, tutorialRunId });
    if (!active || index !== 0) setOpening(null);
    else if (seen.tutorialRunId !== tutorialRunId) setOpening('intro');
    setListOpen(false);
    setExpanded(false);
    if (active && !seen.active) {
      setOpenCount((n) => n + 1);
      setFolded(false);
    }
    if (active && seen.active && index === STEPS.length && seen.index < STEPS.length && !prefersReducedMotion()) {
      setBurst((n) => (n ?? 0) + 1);
    }
  }
  const orientation = !modal && !folded && !listOpen && (placement.surface === 'rail' || placement.surface === 'phoneDock')
    ? opening : null;
  const endBurst = useCallback(() => setBurst(null), []);

  // The horn's output opens and its sample decodes on the last step, inside the learner's
  // gestures there, so the finish plays it whole on a running context and never as a surprise
  // before any gesture. Leaving the last step any other way than to the finish card (Back, a
  // jump, closing the tutorial) releases the output again; the burst's own playback suspends it
  // once the horn ends.
  const lastStep = active && index === STEPS.length - 1;
  useEffect(() => {
    if (!lastStep || !confettiSoundOn()) return;
    preloadConfettiSound();
    if (navigator.userActivation?.hasBeenActive) primeConfettiSound();
    window.addEventListener('pointerdown', primeConfettiSound, true);
    window.addEventListener('keydown', primeConfettiSound, true);
    return () => {
      window.removeEventListener('pointerdown', primeConfettiSound, true);
      window.removeEventListener('keydown', primeConfettiSound, true);
      if (store.getState().tutorialStep !== STEPS.length) releaseConfettiSound();
    };
  }, [lastStep, store]);
  useEffect(() => {
    if (!active) releaseConfettiSound();
  }, [active]);
  useEffect(() => () => releaseConfettiSound(), []);

  // Repeat step undoes the book to where a finished step began, then starts that step again.
  const [checkpoints] = useState(() => new StepCheckpoints());
  useEffect(() => {
    checkpoints.observe(store.getState());
    return store.subscribe((s) => checkpoints.observe(s));
  }, [checkpoints, store]);
  const [restarts, setRestarts] = useState(0);
  const restartAt = useRef<number | null>(null);
  const arrivalKey = `${tutorialRunId}:${openCount}:${index}:${restarts}`;
  const [arrival, setArrival] = useState<Arrival | null>(null);
  const current = arrival?.key === arrivalKey ? arrival : null;
  const starting = step !== null && current === null;

  // Arrival: the starter puts the studio where the step begins, then the snapshot is taken.
  useEffect(() => {
    if (!step) return;
    const { isCurrent, cancel } = arrivalGuard(store, index);
    void (async () => {
      try {
        await step.starter(store.getState, SAMPLE_MANIFEST, isCurrent);
      } catch {
        // A starter only arranges views; the learner can still do the step by hand.
      }
      if (!isCurrent()) return;
      const snapshot = store.getState();
      const restart = restartAt.current === index;
      restartAt.current = null;
      // A step finished earlier in this history shows its result again while every row that
      // rechecks the book still holds, though rows that open a dialog or panel no longer do.
      const finished = !restart && checkpoints.get(index, snapshot)?.finished !== undefined &&
        checkRows(step, ALL_ROWS(step), snapshot, evidence({ starter: snapshot, sample: visitSample(snapshot, null) }))
          .latched === step.rows.length;
      const fresh = checkpoints.arrive(index, snapshot, {
        restart,
        finished: finished || walksThrough(step, snapshot),
      });
      setArrival((prev) => {
        const visit = { starter: snapshot, sample: visitSample(snapshot, prev) };
        const progress = finished ? ALL_ROWS(step) : checkRows(step, { latched: 0, skipped: NO_ROWS }, snapshot, evidence(visit));
        return {
          key: arrivalKey, ...visit, ...progress,
          searched: snapshot.activeModal?.kind === 'commandPalette',
          reviewedThrough: progress.latched,
          fresh,
        };
      });
    })();
    return cancel;
  }, [arrivalKey, step, index, store, checkpoints]);

  const finishedNow = !!step && !!current && current.latched === step.rows.length;
  useEffect(() => {
    if (finishedNow) checkpoints.finish(index, store.getState());
  }, [finishedNow, checkpoints, index, store]);

  // Observe transitions, including short-lived events between React renders.
  const currentKey = current?.key ?? null;
  useEffect(() => {
    if (!step || currentKey === null) return;
    return store.subscribe((s, previous) => {
      setArrival((prev) => {
        if (!prev || prev.key !== currentKey) return prev;
        const sample = s.activeChapter === previous.activeChapter && s.textDrafts === previous.textDrafts
          ? prev.sample : visitSample(s, prev);
        const visit = sample === prev.sample ? prev : { ...prev, sample };
        const progress = checkRows(step, visit, s, evidence(visit), previous);
        if (progress === visit) return visit;
        const searched = visit.searched || s.activeModal?.kind === 'commandPalette';
        return { ...visit, ...progress, searched };
      });
    });
  }, [currentKey, step, store]);

  // Keep earned progress, but point the checklist and ring back to Check while the preview
  // is stale. Restoring the checked limits makes that preview usable again.
  const completed = current?.latched ?? 0;
  const atTighten = step?.rows[completed]?.id === 'endings.tightenSpacing';
  const preview = useNudgePreview(atTighten)?.report;
  const needsCheck = atTighten && !(preview?.dry_run && preview.actions.some((a) => a.resolved));
  const latched = needsCheck ? completed - 1 : completed;
  const skipped = step?.id === 'export' && completed > 0 && !current?.searched
    ? SEARCH_ROWS : current?.skipped ?? NO_ROWS;
  const outcome = step && current ? lessonResult(step, current, current.reviewedThrough) : null;
  // A pass can finish the quotes step with no curled passage to show, so say only what it did.
  const curled = useStudioSelector((s) => outcome === 'tutorial.result.quotes' && curledPassage(s));
  const result = outcome === 'tutorial.result.quotes' && !curled ? 'tutorial.result.quotesApplied' : outcome;
  const layout = useStudioShallow((s) => result === 'tutorial.result.endings' ? {
    diagnostics: s.diagnostics,
    volumeSettings: s.volumeSettings,
    compileState: s.compileState,
    typographyPending: s.typographyPending,
    overridesOpen: s.inspectorOpen && s.inspectorOpenSections.includes('overrides'),
  } : null);
  const starter = current?.starter;
  const endings = useMemo(() => layout && starter ? changedEndings(starter, layout) : undefined,
    [starter, layout]);
  // Take the same pre-edit layout as the notice. The reader may have changed the book
  // since arrival, even if the number of short pages stayed the same.
  const onSpacingApplied = useCallback((before: StudioStore) => {
    setArrival((prev) => prev?.key === arrivalKey && sameVisit(before, prev.starter)
      ? { ...prev, starter: before, spacing: undefined } : prev);
  }, [arrivalKey]);
  // Reveal each comparison once. Recompiling or closing the Inspector must not pull the reader back.
  const revealed = useRef(false);
  useLayoutEffect(() => { revealed.current = false; }, [starter, arrivalKey]);
  useLayoutEffect(() => {
    if (!endings || revealed.current) return;
    const s = store.getState();
    if (s.tutorialStep !== index || s.tutorialRunId !== tutorialRunId) return;
    revealed.current = true;
    if (s.inspectorOpen) s.openInspector({ addSections: ['overrides'], changedOverrides: true });
  }, [endings, arrivalKey, store, index, tutorialRunId]);

  // On Back or resume only the printed overrides are evidence. Never reconstruct a
  // before count from saved settings or include drop caps and other books' overrides.
  const spacingChapters = useMemo(() => {
    if (endings) return endings.chapters;
    const overrides = layout?.volumeSettings?.layout.chapter_overrides;
    return layout?.diagnostics?.chapters.flatMap(({ node_id: id }) => {
      const saved = overrides?.[id];
      return saved?.leading_delta_pt || saved?.tracking_em ? [id] : [];
    });
  }, [endings, layout]);
  const inspecting = layout?.overridesOpen && !!(endings || current?.spacing);
  // Selecting another adjusted chapter in the outline shows the same editor as Tune.
  // Its draft takes precedence over the saved values, so only explain a clean selection.
  const { selected, draft } = useStudioShallow((s) => {
    const selected = inspecting ? s.selectedNodeId : null;
    const fields = selected === null ? undefined : s.inspectorOverrideDrafts[selected];
    return {
      selected,
      draft: !!(fields?.leading_delta_pt || fields?.tracking_em || s.inspectorSeedOverride?.nodeId === selected),
    };
  });
  const selectedOverride = selected !== null && !!spacingChapters?.includes(selected);
  // Remember that visit just like Tune, so returning to the first chapter does not ask again.
  const visitedOther = !!inspecting && selectedOverride && selected !== starter?.selectedNodeId;
  if (visitedOther && current && current.spacing !== 'seen') setArrival({ ...current, spacing: 'seen' });
  const viewed = current?.spacing === 'seen' || visitedOther;
  const reviewingSpacing = inspecting && !viewed;
  const tuneId = reviewingSpacing && spacingChapters
    ? spacingChapters.find((id) => id !== selected) ?? spacingChapters[0]
    : undefined;
  const tuneChapter = tuneId === undefined ? undefined
    : layout?.diagnostics?.chapters.find((chapter) => chapter.node_id === tuneId);
  const onTuneOverride = (nodeId: number) => {
    if (!spacingChapters?.includes(nodeId)) return;
    setArrival((prev) => prev && prev.starter === starter ? { ...prev, spacing: 'seen' } : prev);
  };

  const { breakDiagnostics, breakPage } = useStudioShallow((s) => ({
    breakDiagnostics: result === 'tutorial.result.break' ? s.diagnostics : null,
    breakPage: result === 'tutorial.result.break' ? s.activeSpreadPage : 0,
  }));
  const breaks = useMemo(() => breakDiagnostics ? breakExamples(breakDiagnostics, breakPage) : undefined,
    [breakDiagnostics, breakPage]);
  const markedLine = breaks?.find((issue) => issue.bounds);
  // Once the guard is back on, the lines it moved are no longer isolated, so the result names
  // the pages and the change cues mark where the lines were from what the learner saw here.
  if (breaks?.length && current && !sameBreaks(current.seenBreaks, breaks)) {
    setArrival({ ...current, seenBreaks: breaks });
  }
  const seenBreaks = current?.seenBreaks;
  const isolated = useMemo(() => seenBreaks?.length
    ? [...new Set(seenBreaks.map((line) => line.page))].sort((a, b) => a - b) : undefined, [seenBreaks]);
  const restored = result === 'tutorial.result.restored' && !!isolated?.length;
  useLayoutEffect(() => {
    if (!restored || !isolated) return;
    const s = store.getState();
    if (s.tutorialStep !== index || s.tutorialRunId !== tutorialRunId || s.canvasView !== 'spread') return;
    const total = s.diagnostics?.total_pages ?? 0;
    if (spreadStart(s.activeSpreadPage, total) !== spreadStart(isolated[0], total)) s.setActiveSpreadPage(isolated[0]);
  }, [restored, isolated, store, index, tutorialRunId]);
  const { chapter, reviewing, options } = useStudioShallow((s) => ({
    chapter: step?.id === 'edit' || step?.id === 'quotes' ? s.activeChapter : null,
    reviewing: step?.id === 'quotes' && s.canvasView === 'edit' && s.rightToolPanel === 'smart',
    options: active ? s.activeModal?.kind : undefined,
  }));
  const quotes = step?.id === 'quotes' && chapter && current
    ? quoteExample(current.starter.activeChapter, chapter, result === 'tutorial.result.quotes') : undefined;

  const sample = current?.sample ?? null;
  const hasMarker = !!sample && chapter?.blocks.some((block) =>
    block.index === sample.targets.markerBlock && block.text === sample.markerParagraph);

  const sewingSide = useStudioSelector((s) => result === 'tutorial.result.impose' ? sewingExample(s) : undefined);
  // Reveal the fold once. Turning a sheet while reading the result must still work.
  useLayoutEffect(() => {
    if (result !== 'tutorial.result.impose') return;
    const s = store.getState();
    if (s.tutorialStep === index && s.tutorialRunId === tutorialRunId) showSewingMarks(s, SAMPLE_MANIFEST);
  }, [result, store, index, tutorialRunId]);

  // What the learner's change did, read like the ring's cues: as text, so an unrelated store
  // change renders nothing new.
  const changeText = useStudioSelector((s) => {
    // Another book opened meanwhile: its layout is not this visit's change.
    if (!step?.changeCues || !current || starting || !sameVisit(s, current.starter)) return '';
    const done = current.latched === step.rows.length;
    const found = step.changeCues(s, { ...evidence(current), latched: current.latched, done, seenBreaks: seenBreaks ?? NO_BREAKS });
    return found.length ? JSON.stringify(found) : '';
  });
  const dismissed = current?.dismissed ?? NO_KEYS;
  const changeCues = useMemo(
    () => shownCues(changeText ? JSON.parse(changeText) as ChangeCue[] : NO_CHANGES, dismissed),
    [changeText, dismissed],
  );
  const dismissChangeCue = useCallback((key: string) => {
    setArrival((prev) => prev?.key === arrivalKey && !prev.dismissed?.includes(key)
      ? { ...prev, dismissed: [...(prev.dismissed ?? []), key] } : prev);
  }, [arrivalKey]);
  // The spots that show what the learner's change did on this visit, less those hidden, for the
  // canvas and the Text view; × hides one until the learner leaves the step.
  const changeMarks = useMemo(
    () => changeCues.length ? { cues: changeCues, dismiss: dismissChangeCue } : NO_CHANGE_CUES,
    [changeCues, dismissChangeCue],
  );
  // Turn to each change once, as it arrives. The learner may turn away from it after that.
  const revealedCues = useRef(new Set<string>());
  useLayoutEffect(() => { revealedCues.current = new Set(); }, [arrivalKey]);
  // Outside a tutorial, or with no cue to show, a canvas change renders nothing here.
  const hasCues = active && changeCues.length > 0;
  const onSpread = useStudioSelector((s) => hasCues && s.canvasView === 'spread' && s.diagnostics !== null);
  useLayoutEffect(() => {
    if (!onSpread || !changeCues.length) return;
    const s = store.getState();
    if (!starter || !sameVisit(s, starter) || !s.diagnostics) return;
    const page = pageToReveal(changeCues, revealedCues.current, s.activeSpreadPage, s.diagnostics.total_pages);
    for (const cue of changeCues) if ('page' in cue.anchor) revealedCues.current.add(cue.key);
    if (page !== null) s.setActiveSpreadPage(page);
  }, [changeCues, onSpread, store, starter]);
  const endingMove = useMemo<EndingMove | undefined>(
    () => endings && starter && layout ? movedEndings(starter, layout, endings)[0] : undefined,
    [endings, starter, layout],
  );

  const nextCue = !!(orientation || result) && !listOpen && !changingBook;
  const practice = useParagraphPractice(!starting && step?.rows[latched]?.id === 'edit.fixParagraph', sample);
  const row = step?.rows[latched];
  const ringEnv = useMemo<RingEnv>(
    () => ({ phone, practice: practice.phase, touch: coarse, marker: sample !== null }),
    [phone, practice.phase, coarse, sample],
  );
  // Every consumer of the guide renders with this provider, and the Studio always mounts it. The
  // cues are read on each store change but kept as text, so an edit renders the guide only when
  // it changes what the task asks, and a closed guide reads nothing.
  const cueText = useStudioSelector((s) => (row && !starting ? JSON.stringify(row.cues(s, ringEnv)) : ''));
  const cues = useMemo<readonly Cue[]>(() => (cueText ? JSON.parse(cueText) : NO_CUES), [cueText]);
  const [found, setFound] = useState<RingFind | null>(null);
  const onRingFound = useCallback((next: RingFind) => {
    setFound((prev) => (prev?.target === next.target && prev.label === next.label ? prev : next));
  }, []);
  const instruction = instructionFor(cues, found);
  const firstChapter = useStudioSelector((s) => {
    const node = practice.phase === 'chapter' && s.structure
      ? findNodeSummary(s.structure.tree, firstChapterId(s)) : null;
    return node ? nodeDisplayTitle(node) : '';
  });
  // A phone bar replaces the guide, but Apply and Return are still the learner's next targets.
  const returnToSheet = placement.surface === 'none' && peekActive;
  const savingMarker = phoneKeyBarActive && step?.rows[latched]?.id === 'edit.fixParagraph';
  // A raised guide covers the action beneath it. A top-layer ring would frame the guide's own controls.
  const ringOn =
    step !== null && !starting && !removing && !listOpen && !expanded && (placement.surface !== 'none' || savingMarker || returnToSheet);

  // Leave focus in a dialog, a field being edited, or a spotlight target.
  // A fold from inside the dock hands focus to the strip's Expand button once the strip shows,
  // so the keyboard never drops to the page. Both wait until the lazy tutorial surface mounts
  // before latching.
  const focusedKeyRef = useRef<string | null>(null);
  const focusStripRef = useRef(false);
  const notifySurfaceMount = useCallback(() => {
    if (focusStripRef.current && placement.surface === 'strip') {
      const expandBtn = document.querySelector<HTMLElement>(
        '[data-tutorial-strip] [data-tutorial-target="expand"]',
      );
      if (expandBtn) {
        focusStripRef.current = false;
        expandBtn.focus({ preventScroll: true });
        return;
      }
    }
    if (!active || focusedKeyRef.current === arrivalKey) return;
    const focused = document.activeElement;
    const spotlight = store.getState().spotlight;
    if (
      modal ||
      focused?.matches('input, textarea, select, [contenteditable=""], [contenteditable="true"]') ||
      (spotlight && focused?.closest(spotlight.selector))
    ) {
      focusedKeyRef.current = arrivalKey;
      return;
    }
    const title = document.querySelector<HTMLElement>('[data-tutorial-title]');
    if (!title) return;
    focusedKeyRef.current = arrivalKey;
    title.focus({ preventScroll: true });
  }, [active, arrivalKey, modal, placement.surface, store]);

  useEffect(() => {
    if (!active) {
      focusedKeyRef.current = null;
      focusStripRef.current = false;
      return;
    }
    notifySurfaceMount();
  }, [active, notifySurfaceMount]);

  const foldFromDock = useCallback(() => {
    const dock = document.querySelector('[data-tutorial-dock]');
    focusStripRef.current = dock !== null && dock.contains(document.activeElement);
    setOpening(null);
    setFolded(true);
  }, []);

  // Escape: a modal, the nav drawer or Quick Find, the block editor and the inspector each take
  // it first; then the step list closes, then the raised sheet, then the dock folds to the strip.
  // Escape never ends the tutorial.
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"], [data-testid="quick-find-bar"]')) {
        return;
      }
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      if (store.getState().inspectorOpen) return;
      if (listOpen) {
        e.preventDefault();
        setListOpen(false);
        document.querySelector<HTMLElement>('[data-tutorial-target="steps"]')?.focus();
      } else if (expanded) {
        e.preventDefault();
        keepGuideFocus();
        setExpanded(false);
      } else if (placement.surface === 'rail' || placement.surface === 'phoneDock') {
        e.preventDefault();
        foldFromDock();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [active, listOpen, expanded, placement.surface, store, foldFromDock]);

  const redoable = !!step?.changesBook && !!result && !!current && !current.fresh && !changingBook;
  const undoDepth = useStudioSelector((s) => (redoable ? s.structure?.undo_depth ?? null : null));
  const redoFrom = redoable
    ? checkpoints.get(index, store.getState()) : null;
  // Without a change of its own in history, a rewind would take back nothing of this step.
  const canRedoStep = undoDepth !== null && redoFrom?.worked !== undefined && !modal;
  const rewinding = useRef(false);
  const redoStep = useCallback(async () => {
    const s = store.getState();
    const from = checkpoints.get(index, s);
    if (rewinding.current || !from || !current || !sameVisit(s, current.starter) || bookChanging(s)) return;
    rewinding.current = true;
    try {
      // A refused or failed rewind leaves the book where the engine says it is, and the step as it was.
      if (await s.rewindHistory(from.depth) !== 'done') return;
      const after = store.getState();
      if (!sameVisit(after, current.starter)) return;
      // Undo restores each change exactly, so anything else means history no longer held the start.
      if (after.structure?.undo_depth !== from.depth || settingsKey(after) !== from.settings) {
        after.pushToast('warn', t('toast.historyChanged'));
        return;
      }
      keepGuideFocus();
      restartAt.current = index;
      setRestarts((n) => n + 1);
    } finally {
      rewinding.current = false;
    }
  }, [store, checkpoints, index, current, t]);

  const navigate = useCallback(
    (to: number | null) => {
      setOpening(null);
      setListOpen(false);
      keepGuideFocus();
      setTutorialStep(to);
    },
    [setTutorialStep],
  );
  const actions = useMemo<GuideActions>(
    () => ({
      back: () => {
        if (orientation === 'map') setOpening('intro');
        else navigate(Math.max(0, index - 1));
      },
      next: () => {
        if (orientation) {
          keepGuideFocus();
          setOpening(orientation === 'intro' ? 'map' : null);
          return;
        }
        if (result && current && step) {
          // Recheck across event boundaries. A changed choice must never turn an
          // already-rendered Next button into an implicit Skip.
          const s = store.getState();
          if (bookChanging(s) || !sameVisit(s, current.starter)) return;
          if (checkRows(step, current, s, evidence(current)) !== current) return;
          if (current.latched < step.rows.length) {
            keepGuideFocus();
            setArrival((prev) => prev === current
              ? { ...prev, reviewedThrough: current.latched }
              : prev);
            return;
          }
        }
        navigate(Math.min(STEPS.length, index + 1));
      },
      locate: () => {
        if (expanded) setExpanded(false);
        if (practice.phase === 'remove') practice.selectMarker();
        setLocate((id) => id + 1);
      },
      showOverrides: !inspecting && spacingChapters?.length && !modal && current ? () => {
        const s = store.getState();
        if (!sameVisit(s, current.starter) || s.diagnostics !== layout?.diagnostics || modalDialogOpen()) return;
        setExpanded(false);
        setArrival((prev) => prev?.starter === current.starter ? { ...prev, spacing: 'replay' } : prev);
        s.openInspector({ addSections: ['overrides'], changedOverrides: true });
      } : undefined,
      showLines: markedLine && !modal ? () => {
        const s = store.getState();
        if (!current || !sameVisit(s, current.starter) || s.diagnostics !== breakDiagnostics) return;
        s.jumpToSpreadPage(markedLine.page, markedLine.node_id ?? undefined, markedLine.block_index ?? undefined);
        s.showBreakLines();
      } : undefined,
      redoStep: canRedoStep ? () => void redoStep() : undefined,
      close: () => navigate(null),
      toggleList: () => setListOpen((open) => !open),
      jump: navigate,
      done: () => {
        keepGuideFocus();
        finishTutorial();
      },
      bookshelf: modal || !canLeave ? undefined : () => {
        const s = store.getState();
        if (!canReturnHome(s) || modalDialogOpen()) return;
        s.requestCloseProject();
      },
    }),
    [index, navigate, finishTutorial, modal, canLeave, store, orientation, current, result, step, expanded, practice, breakDiagnostics, markedLine,
      inspecting, spacingChapters, layout, canRedoStep, redoStep],
  );

  const unfoldable = folded && !modal && (phone || (!inspectorOpen && (!editReviewOpen || roomy)));
  const value: TutorialRuntime = {
    active,
    index,
    step,
    starting,
    arrivalKey,
    phone,
    placement,
    setShortInspector,
    expanded,
    ringOn,
    cues,
    ringEnv,
    onRingFound,
    returnToSheet,
    spacingChapters: reviewingSpacing ? spacingChapters : undefined,
    onTuneOverride: reviewingSpacing ? onTuneOverride : undefined,
    onSpacingApplied: step?.id === 'endings' && current ? onSpacingApplied : undefined,
    orientation: removing ? null : orientation,
    nextCue,
    locate,
    practice,
    state: {
      index, latched, skipped, listOpen, coarse, mac, orientation, result, breaks, endings, endingMove, sewingSide,
      isolatedPages: result === 'tutorial.result.restored' ? isolated : undefined,
      tuneChapter, spacingSeen: viewed && selectedOverride && !draft,
      practice: practice.phase, changingBook, firstChapter, instruction, quotes, sample, hasMarker, reviewing, options, exported,
    },
    actions,
    expand: () => {
      // Unfolding re-enters the same step, including when a sheet opens above the strip.
      if (!expanded) focusedKeyRef.current = null;
      if (!unfoldable) {
        setExpanded((open) => !open);
        return;
      }
      // The ribbon tab sheet holds the bottom slot the phone dock unfolds into.
      if (phone && ribbonSheetOpen) setRibbonSheetOpen(false);
      setFolded(false);
    },
    fold: foldFromDock,
    burst,
    endBurst,
    notifySurfaceMount,
  };

  return (
    <TutorialContext.Provider value={value}>
      <ChangeCuesContext.Provider value={changeMarks}>
        {children}
        {active && <ChangeAnnouncer visit={arrivalKey} />}
      </ChangeCuesContext.Provider>
    </TutorialContext.Provider>
  );
}
