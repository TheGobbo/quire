import { type ReactNode, type Ref, useLayoutEffect, useRef } from 'react';
import type { WidowOrphanIssue } from '@/client/types';
import { type MessageKey, type Translate, useI18n } from '@/i18n';
import { QButton, type TrackedBox } from '@/ui';
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  Eye,
  Fleuron,
  FolderOpen,
  GraduationCap,
  Search,
  X,
} from '@/ui/icons';
import { SAMPLE_MANIFEST } from './manifest';
import { OrientationCard, type Orientation } from './Orientation';
import type { ParagraphPractice } from './useParagraphPractice';
import { STEPS, type TutorialRow, type TutorialStep } from './steps';
import styles from './Tutorial.module.css';

/**
 * Presentational pieces of the tutorial guide. Every piece renders from props alone, so the
 * dock, the pinned card, the strip and the phone sheet share one body and the invariants (no
 * numbered marks, no callouts) can be checked without a browser.
 */

export type MarkState = 'done' | 'current' | 'upcoming';

/** Item states for a list where the first `current` items are done. */
/** Marks for `count` rows with `current` passed; a `skipped` row keeps its unticked mark. */
export function markStates(count: number, current: number, skipped: readonly number[] = []): MarkState[] {
  return Array.from({ length: count }, (_, i) =>
    skipped.includes(i) ? 'upcoming' : i < current ? 'done' : i === current ? 'current' : 'upcoming',
  );
}

export function rowLabel(t: Translate, row: TutorialRow): string {
  const params = row.labelParams
    ? Object.fromEntries(Object.entries(row.labelParams).map(([name, key]) => [name, t(key)]))
    : undefined;
  return t(row.label, params);
}

/** Marks the setting value the learner must pick, apart from the control labels around it. */
function ValueMark({ children }: { children: ReactNode }) {
  return <span className={styles.value}>{children}</span>;
}

/** A row's label with its `{value}` placeholder rendered as the marked value. */
function RowText({ row }: { row: TutorialRow }) {
  const { t } = useI18n();
  const valueKey = row.labelParams?.value;
  if (!valueKey) return <>{rowLabel(t, row)}</>;
  const slot = '\u0000';
  const params = Object.fromEntries(
    Object.entries(row.labelParams ?? {}).map(([name, key]) => [name, name === 'value' ? slot : t(key)]),
  );
  const [before, after = ''] = t(row.label, params).split(slot);
  return (
    <>
      {before}
      <ValueMark>{t(valueKey)}</ValueMark>
      {after}
    </>
  );
}

/** The search shortcut as the learner's keyboard labels it. */
export function searchShortcut(t: Translate, mac: boolean): string {
  return mac ? t('tutorial.searchShortcutMac') : t('palette.shortcut');
}

/** The step's body for this device: the touch body on touch, else the shortcut for this keyboard. */
export function stepBody(t: Translate, step: TutorialStep, state: Pick<GuideState, 'coarse' | 'mac'>): string {
  const key = state.coarse && step.bodyTouch ? step.bodyTouch : step.body;
  return t(key, { shortcut: searchShortcut(t, state.mac) });
}

/** What the guide shows: `index === STEPS.length` is the finish card. */
export interface GuideState {
  index: number;
  orientation: Orientation;
  result: MessageKey | null;
  breaks?: readonly WidowOrphanIssue[];
  practice?: ParagraphPractice['phase'];
  changingBook?: boolean;
  /** Rows of the current step that passed, in order. */
  latched: number;
  /** Rows below `latched` the learner never did (the step was completed another way). */
  skipped: readonly number[];
  listOpen: boolean;
  /** Touch input: the search step and the finish tip name the search icon, not a shortcut. */
  coarse: boolean;
  /** A Mac: the search shortcut reads Cmd+K, not Ctrl+K. */
  mac: boolean;
}

export interface GuideActions {
  back: () => void;
  next: () => void;
  locate: () => void;
  close: () => void;
  toggleList: () => void;
  jump: (index: number) => void;
  done: () => void;
  importFile: (() => void) | undefined;
}

function stepAt(index: number): TutorialStep | null {
  return STEPS[index] ?? null;
}

/** 1-based step number for "Step n of 7"; the finish card counts as the last step. */
function stepNumber(index: number): number {
  return Math.min(index + 1, STEPS.length);
}

/** Done is a clean check mark, current a filled dot, upcoming a hollow ring: never a number. */
export function StepMark({ state, small = false }: { state: MarkState; small?: boolean }) {
  return (
    <span
      className={`${styles.mark} ${small ? styles.markSmall : ''}`}
      data-state={state}
      aria-hidden="true"
    >
      {state === 'done' && <Check size={small ? 10 : 12} />}
    </span>
  );
}

function Instruction({ row, state, locate, compact }: {
  row: TutorialRow;
  state: GuideState;
  locate: () => void;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const practice = row.id === 'edit.fixParagraph' && state.practice;
  const text = () => {
    switch (practice) {
      case 'open': return t('tutorial.row.openText');
      case 'remove': return t(state.coarse ? 'tutorial.row.fixParagraph' : 'tutorial.deleteSelection');
      case 'wrong': return t('tutorial.wrongEdit');
      case 'undo': return t('topbar.undo');
      case 'saving':
      case 'save': return t('common.save');
      default: return <RowText row={row} />;
    }
  };
  return (
    <QButton
      variant="ghost"
      size="xs"
      testId="tutorial-locate"
      className={styles.locate}
      onClick={locate}
      disabled={practice === 'saving'}
      title={compact ? t('tutorial.locate') : undefined}
    >
      <span>{text()}</span>
      <span className={styles.show}>
        <Eye size={15} />
        <span className={compact ? 'q-sr-only' : undefined}>{t('tutorial.locate')}</span>
      </span>
    </QButton>
  );
}

function resultText(t: Translate, message: MessageKey, issues?: readonly WidowOrphanIssue[]) {
  if (message !== 'tutorial.result.break' || !issues) return t(message);
  if (!issues.length) return t('inspector.noWidows');
  const widow = issues.find((issue) => issue.kind === 'widow');
  const orphan = issues.find((issue) => issue.kind === 'orphan');
  return widow && orphan
    ? t('tutorial.result.breakPages', { widow: widow.page, orphan: orphan.page })
    : t(message);
}

function LessonResult({ message, breaks }: { message: MessageKey; breaks?: GuideState['breaks'] }) {
  const { t } = useI18n();
  const saved = message === 'tutorial.result.saved';
  const { markerParagraph, markerText } = SAMPLE_MANIFEST;
  const [before, after] = markerParagraph.split(markerText);
  const left = before.trimEnd().split(' ').at(-1);
  const right = after.trimStart().split(' ').slice(0, 2).join(' ');
  return (
    <div role="status" data-testid="tutorial-result" className={styles.result}>
      {resultText(t, message, breaks)}
      {saved && (
        <dl className={styles.diff}>
          <dt>{t('tutorial.before')}</dt><dd>…{left} <del>{markerText}</del> {right}…</dd>
          <dt>{t('tutorial.after')}</dt><dd>…{left} {right}…</dd>
        </dl>
      )}
    </div>
  );
}

/** Keep the active instruction in view even when the inspector lesson fills a short rail. */
export function RowChecklist({ step, state, actions }: {
  step: TutorialStep;
  state: GuideState;
  actions: GuideActions;
}) {
  const { t } = useI18n();
  const { latched, skipped, result, listOpen } = state;
  const states = markStates(step.rows.length, latched, skipped);
  const list = useRef<HTMLUListElement>(null);
  useLayoutEffect(() => {
    if (listOpen) return;
    const current = list.current?.querySelector('[aria-current]');
    if (result) list.current?.parentElement?.scrollTo({ top: 0 });
    else current?.scrollIntoView({ block: 'nearest' });
  }, [latched, result, listOpen]);
  return (
    <ul ref={list} className={styles.checks} aria-label={t('tutorial.yourTask')} data-review={result ? '' : undefined}>
      {step.rows.map((row, i) => {
        const active = states[i] === 'current' && !result;
        return (
          <li
            key={row.id}
            className={styles.check}
            data-state={states[i]}
            data-testid={`tutorial-row-${row.id}`}
            aria-current={active ? 'step' : undefined}
          >
            {active ? (
              <Instruction row={row} state={state} locate={actions.locate} />
            ) : (
              <>
                <StepMark state={states[i]} />
                <span className={styles.checkLabel}><RowText row={row} /></span>
                {states[i] === 'done' && <span className="q-sr-only">{t('tutorial.rowDone')}</span>}
              </>
            )}
          </li>
        );
      })}
    </ul>
  );
}

export function RowPips({
  step,
  latched,
  skipped,
}: {
  step: TutorialStep;
  latched: number;
  skipped?: readonly number[];
}) {
  return (
    <span className={styles.pips} data-testid="tutorial-pips" aria-hidden="true">
      {markStates(step.rows.length, latched, skipped).map((state, i) => (
        <StepMark key={i} state={state} small />
      ))}
    </span>
  );
}

function CurrentTask({ step, state, actions, expanded }: {
  step: TutorialStep;
  state: GuideState;
  actions: GuideActions;
  expanded?: boolean;
}) {
  const { t } = useI18n();
  if (state.result) return <span role="status">{resultText(t, state.result, state.breaks)}</span>;
  const row = step.rows[state.latched];
  if (!row) return <>{t(step.title)}</>;
  return expanded ? <RowText row={row} /> : <Instruction row={row} state={state} locate={actions.locate} compact />;
}

/** One placement renders the guide at a time, so the step list's id is unique on the page. */
const STEP_LIST_ID = 'tutorial-step-list';

function StepButton({ state, actions }: { state: GuideState; actions: GuideActions }) {
  const { t } = useI18n();
  return (
    <QButton
      variant="ghost"
      size="xs"
      className={styles.stepButton}
      title={t('tutorial.allSteps')}
      ariaExpanded={state.listOpen}
      ariaControls={state.listOpen ? STEP_LIST_ID : undefined}
      tutorialTarget="steps"
      testId="tutorial-step-button"
      onClick={actions.toggleList}
    >
      {t('tutorial.stepOf', { n: stepNumber(state.index), total: STEPS.length })}
      <ChevronDown size={13} />
    </QButton>
  );
}

function CloseButton({ actions }: { actions: GuideActions }) {
  const { t } = useI18n();
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={<X size={14} />}
      ariaLabel={t('common.close')}
      title={t('tutorial.closeTip')}
      testId="tutorial-close"
      onClick={actions.close}
    />
  );
}

/** Every step by title; any one is a click away. */
export function StepList({ index, onJump }: { index: number; onJump: (index: number) => void }) {
  const { t } = useI18n();
  const states = markStates(STEPS.length, index);
  const move = (from: HTMLElement, delta: number) => {
    const options = Array.from(
      from.parentElement?.querySelectorAll<HTMLElement>('[role="option"]') ?? [],
    );
    options[(options.indexOf(from) + delta + options.length) % options.length]?.focus();
  };
  return (
    <ul
      className={styles.stepList}
      role="listbox"
      id={STEP_LIST_ID}
      aria-label={t('tutorial.allSteps')}
      data-testid="tutorial-step-list"
    >
      {STEPS.map((step, i) => (
        <li
          key={step.id}
          role="option"
          tabIndex={i === Math.min(index, STEPS.length - 1) ? 0 : -1}
          aria-selected={i === index}
          className={styles.stepOption}
          data-state={states[i]}
          onClick={() => onJump(i)}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault();
              move(e.currentTarget, e.key === 'ArrowDown' ? 1 : -1);
            } else if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              onJump(i);
            }
          }}
        >
          <StepMark state={states[i]} />
          <span>{t(step.title)}</span>
        </li>
      ))}
    </ul>
  );
}

function ProgressLine({ index }: { index: number }) {
  const { t } = useI18n();
  const n = stepNumber(index);
  return (
    <div
      className={styles.progress}
      role="progressbar"
      aria-label={t('file.tutorialBook')}
      aria-valuemin={0}
      aria-valuemax={STEPS.length}
      aria-valuenow={n}
    >
      <span style={{ width: `${(n / STEPS.length) * 100}%` }} />
    </div>
  );
}

function NextButton({ state, actions }: { state: GuideState; actions: GuideActions }) {
  const { t } = useI18n();
  const ready = !!(state.orientation || state.result);
  const start = state.orientation === 'intro';
  return (
    <QButton
      key={state.orientation ?? state.result ?? state.index}
      variant={ready ? 'primary' : 'ghost'}
      size="sm"
      className={styles.next}
      testId="tutorial-next"
      tutorialTarget={ready ? 'next' : undefined}
      disabled={!!state.changingBook && ready}
      onClick={actions.next}
    >
      {t(start ? 'tutorial.start' : ready ? 'tour.next' : 'tutorial.skip')}
      {ready && <ArrowRight size={14} />}
    </QButton>
  );
}

function BackButton({ state, actions }: { state: GuideState; actions: GuideActions }) {
  const { t } = useI18n();
  if (state.orientation === 'intro') return null;
  return (
    <QButton
      variant="ghost"
      size="sm"
      disabled={state.index === 0 && state.orientation !== 'map'}
      testId="tutorial-prev"
      onClick={actions.back}
    >
      {t('tour.prev')}
    </QButton>
  );
}

function FinishButtons({ actions }: { actions: GuideActions }) {
  const { t } = useI18n();
  return (
    <>
      <QButton variant="ghost" size="sm" testId="tutorial-finish-done" onClick={actions.done}>
        {t('tutorial.finish.done')}
      </QButton>
      <QButton
        variant="primary"
        size="sm"
        icon={<FolderOpen size={16} />}
        className={styles.next}
        testId="tutorial-finish-import"
        disabled={!actions.importFile}
        onClick={actions.importFile}
      >
        {t('file.openFile')}
      </QButton>
    </>
  );
}

export function FinishCard({ coarse, mac }: { coarse: boolean; mac: boolean }) {
  const { t } = useI18n();
  return (
    <div className={styles.finish} data-testid="tutorial-finish">
      <Fleuron size={28} strokeWidth={1.5} className={styles.fleuron} />
      <h2 className={styles.title} tabIndex={-1} data-tutorial-title="" data-testid="tutorial-title">
        {t('tutorial.finish.title')}
      </h2>
      <p className={styles.tipLine}>
        {coarse ? (
          <Search size={14} className={styles.tipIcon} />
        ) : (
          <kbd className={styles.kbd}>{searchShortcut(t, mac)}</kbd>
        )}
        <span>{t('palette.title')}</span>
      </p>
    </div>
  );
}

/** Folds the dock to the strip; the strip's own Expand button brings it back. */
function FoldButton({ onFold }: { onFold: () => void }) {
  const { t } = useI18n();
  return (
    <QButton
      variant="ghost"
      size="xs"
      icon={<ChevronDown size={15} />}
      ariaLabel={t('tutorial.fold')}
      title={t('tutorial.fold')}
      ariaExpanded
      tutorialTarget="expand"
      testId="tutorial-expand"
      onClick={onFold}
    />
  );
}

/**
 * The full guide: header, cue, checklist and the Back / Next foot. `onFold` adds the
 * fold control where the body is the dock itself, not a sheet raised from the strip.
 */
export function GuideBody({
  state,
  actions,
  onFold,
  inlineTitle = false,
}: {
  state: GuideState;
  actions: GuideActions;
  onFold?: () => void;
  inlineTitle?: boolean;
}) {
  const { t } = useI18n();
  const step = stepAt(state.index);
  const showBody = (step?.id !== 'inspect' || state.latched === 0) &&
    (step?.id !== 'edit' || step.rows[state.latched]?.id === 'edit.applySmart');
  const title = step && (
    <h2 className={styles.title} tabIndex={-1} data-tutorial-title="" data-testid="tutorial-title">
      {t(state.orientation === 'intro' ? 'tutorial.intro.title' : state.orientation === 'map' ? 'tutorial.views.title' : step.title)}
    </h2>
  );
  return (
    <>
      <div className={styles.scroll}>
        <div className={styles.head}>
          <StepButton state={state} actions={actions} />
          {inlineTitle && title}
          <span className={styles.headEnd}>
            {onFold && <FoldButton onFold={onFold} />}
            <CloseButton actions={actions} />
          </span>
        </div>
        {state.listOpen && <StepList index={state.index} onJump={actions.jump} />}
        <ProgressLine index={state.index} />
        {step ? (
          <>
            {!inlineTitle && title}
            {state.orientation ? (
              <OrientationCard stage={state.orientation} touch={state.coarse} />
            ) : (
              <>
                {state.result ? (
                  <LessonResult message={state.result} breaks={state.breaks} />
                ) : (
                  showBody && <p className={styles.text}>{stepBody(t, step, state)}</p>
                )}
                <RowChecklist step={step} state={state} actions={actions} />
              </>
            )}
          </>
        ) : (
          <FinishCard coarse={state.coarse} mac={state.mac} />
        )}
      </div>
      <div className={styles.foot} data-finish={step ? undefined : ''}>
        {step ? (
          <>
            <BackButton state={state} actions={actions} />
            <NextButton state={state} actions={actions} />
          </>
        ) : (
          <FinishButtons actions={actions} />
        )}
      </div>
    </>
  );
}

/** The compact card pinned above the Craft Inspector: header, title, current row, Back / Next. */
export function PinCard({ state, actions }: { state: GuideState; actions: GuideActions }) {
  const { t } = useI18n();
  const step = stepAt(state.index);
  return (
    <>
      <div className={styles.head}>
        <StepButton state={state} actions={actions} />
        <span className={styles.headEnd}>
          <CloseButton actions={actions} />
        </span>
      </div>
      {state.listOpen && <StepList index={state.index} onJump={actions.jump} />}
      <ProgressLine index={state.index} />
      <h2 className={styles.pinTitle} tabIndex={-1} data-tutorial-title="" data-testid="tutorial-title">
        {t(step ? step.title : 'tutorial.finish.title')}
      </h2>
      {step && (
        <div className={styles.pinRow}>
          <span className={styles.pinTask}>
            <CurrentTask step={step} state={state} actions={actions} />
          </span>
        </div>
      )}
      {step && <RowPips step={step} latched={state.latched} skipped={state.skipped} />}
      <div className={styles.pinFoot} data-finish={step ? undefined : ''}>
        {step ? (
          <>
            <BackButton state={state} actions={actions} />
            <NextButton state={state} actions={actions} />
          </>
        ) : (
          <FinishButtons actions={actions} />
        )}
      </div>
    </>
  );
}

/** One line: step, current row, pips, Back / Next and Expand. `sheet` is the raised guide body. */
export function StripBar({
  state,
  actions,
  phone,
  expanded,
  onExpand,
  sheet,
}: {
  state: GuideState;
  actions: GuideActions;
  phone: boolean;
  expanded: boolean;
  onExpand: () => void;
  sheet?: ReactNode;
}) {
  const { t } = useI18n();
  const step = stepAt(state.index);
  const n = stepNumber(state.index);
  const toggleLabel = t(expanded ? 'tutorial.fold' : 'tutorial.expand');
  return (
    <>
      {sheet}
      <GraduationCap size={15} className={styles.stripCap} />
      <span className={styles.stripStep}>
        {phone ? `${n}/${STEPS.length}` : t('tutorial.stepOf', { n, total: STEPS.length })}
      </span>
      <span className={styles.stripTask}>
        {step ? <CurrentTask step={step} state={state} actions={actions} expanded={expanded} /> : t('tutorial.finish.title')}
      </span>
      {step && <RowPips step={step} latched={state.latched} skipped={state.skipped} />}
      {!expanded && (
        <span className={styles.stripNav}>
          {step ? (
            <>
              {!phone && <BackButton state={state} actions={actions} />}
              <NextButton state={state} actions={actions} />
            </>
          ) : (
            <QButton variant="primary" size="sm" testId="tutorial-finish-done" onClick={actions.done}>
              {t('tutorial.finish.done')}
            </QButton>
          )}
        </span>
      )}
      <QButton
        variant="ghost"
        size="xs"
        icon={expanded ? <ChevronDown size={15} /> : <ChevronUp size={15} />}
        ariaLabel={toggleLabel}
        title={toggleLabel}
        ariaExpanded={expanded}
        tutorialTarget="expand"
        testId="tutorial-expand"
        onClick={onExpand}
      />
    </>
  );
}

/** The ring around the control to touch next: an empty frame that never takes a click. */
export function RingFrame({ box, ref }: { box: TrackedBox; ref?: Ref<HTMLDivElement> }) {
  return (
    <div
      ref={ref}
      className={styles.ring}
      data-testid="tutorial-ring"
      aria-hidden="true"
      style={{ top: box.top, left: box.left, width: box.width, height: box.height }}
    />
  );
}
