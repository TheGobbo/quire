import { type ReactNode, type Ref, useLayoutEffect, useRef } from 'react';
import type { ChapterMetrics, WidowOrphanIssue } from '@/client/types';
import { type MessageKey, type Translate, useI18n } from '@/i18n';
import { QButton, type TrackedBox } from '@/ui';
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  Eye,
  Fleuron,
  GraduationCap,
  RotateCcw,
  X,
} from '@/ui/icons';
import { TutorialRemoval } from '@/features/landing/TutorialRemoval';
import type { QuoteExample } from './editEvidence';
import { SAMPLE_MANIFEST, type SampleManifest } from './manifest';
import { OrientationCard, type Orientation } from './Orientation';
import type { ParagraphPractice } from './useParagraphPractice';
import { type changedEndings, STEPS, type TutorialRow, type TutorialSlice, type TutorialStep } from './steps';
import styles from './Tutorial.module.css';

/**
 * The dock, the pinned card, the strip and the phone sheet share the same instructions
 * and results. Only the placement and the amount of surrounding context change.
 */

export type MarkState = 'done' | 'current' | 'upcoming';

/** Marks for `count` rows with `current` passed; a `skipped` row keeps its unticked mark. */
export function markStates(count: number, current: number, skipped: readonly number[] = []): MarkState[] {
  return Array.from({ length: count }, (_, i) =>
    skipped.includes(i) ? 'upcoming' : i < current ? 'done' : i === current ? 'current' : 'upcoming',
  );
}

// Translate the sentence as a whole. Only the requested choices and literal text get quotes.
function RowText({ row, label = row.label, chapter, sample = SAMPLE_MANIFEST }: {
  sample?: SampleManifest | null;
  row: TutorialRow;
  label?: MessageKey;
  chapter?: string;
}) {
  const { t } = useI18n();
  if (row.id === 'edit.fixParagraph' && sample === null) {
    if (label === 'tutorial.row.openText') return t('topbar.viewEdit');
    if (label === 'tutorial.wrongEdit') return t('tutorial.restoreParagraph');
    if (label === row.label) return t('tutorial.step.edit.title');
  }
  return t(label).split(/\{(\w+)\}/u).map((part, i) => {
    if (i % 2 === 0) return part;
    const key = row.labelParams?.[part];
    const text = part === 'marker' ? sample?.markerText : part === 'chapter' ? chapter : key && t(key);
    if (!text) return `{${part}}`;
    return part === 'value' || part === 'command' || part === 'marker' || part === 'chapter'
      ? <strong key={i} className={styles.value}>{t('tutorial.literal', { text })}</strong>
      : text;
  });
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
  /** Pages whose isolated lines the learner saw before turning the guard on. */
  isolatedPages?: readonly number[];
  sewingSide?: number | null;
  endings?: ReturnType<typeof changedEndings>;
  tuneChapter?: Pick<ChapterMetrics, 'node_id' | 'title'>;
  spacingSeen?: boolean;
  practice?: ParagraphPractice['phase'];
  /** Title of the chapter to return to, while another one is open in Text. */
  firstChapter?: string;
  /** What opens the dialog the current row works in, while that dialog is closed. */
  reopen?: MessageKey | null;
  quotes?: QuoteExample;
  sample?: SampleManifest | null;
  hasMarker?: boolean;
  reviewing?: boolean;
  options?: NonNullable<TutorialSlice['activeModal']>['kind'];
  exported?: boolean;
  changingBook?: boolean;
  /** Rows of the current step that passed, in order. */
  latched: number;
  /** Rows below `latched` the learner never did (the step was completed another way). */
  skipped: readonly number[];
  listOpen: boolean;
  /** Touch input: the search step names the icon instead of a shortcut. */
  coarse: boolean;
  /** A Mac: the search shortcut reads Cmd+K, not Ctrl+K. */
  mac: boolean;
}

export interface GuideActions {
  back: () => void;
  next: () => void;
  locate: () => void;
  showLines?: () => void;
  showOverrides?: () => void;
  /** Undoes the book back to where this finished step began and starts it again. */
  redoStep?: () => void;
  close: () => void;
  toggleList: () => void;
  jump: (index: number) => void;
  done: () => void;
  bookshelf: (() => void) | undefined;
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
    if (row.id === 'typeset.compile' && state.options === 'bookOptions') {
      return t('tutorial.row.closeOptions', { name: t('typeset.bookOptions') });
    }
    if (row.id === 'impose.imposeSheets' && state.options === 'imposeOptions') {
      return t('tutorial.row.closeOptions', { name: t('impose.optionsButton') });
    }
    if (row.id === 'quotes.applySmart' && state.reviewing) {
      return compact ? t('edit.applySmart') : t('tutorial.row.compare', {
        now: t('edit.resultViewNow'), after: t('edit.resultViewAfter'),
      });
    }
    if (state.reopen) return <RowText sample={state.sample} row={row} label={state.reopen} />;
    switch (practice) {
      case 'open': return <RowText sample={state.sample} row={row} label="tutorial.row.openText" />;
      case 'chapter': return <RowText sample={state.sample} row={row} label="tutorial.row.openChapter" chapter={state.firstChapter} />;
      case 'remove': return <RowText sample={state.sample} row={row} label={state.coarse ? row.label : 'tutorial.deleteSelection'} />;
      case 'wrong': return <RowText sample={state.sample} row={row} label="tutorial.wrongEdit" />;
      case 'undo': return t('topbar.undo');
      case 'lost': return t('tutorial.paragraphLost');
      case 'saving':
      case 'save': return t('common.apply');
      default: return <RowText sample={state.sample} row={row} />;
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

function MarkerExcerpt({ saved = false, sample = SAMPLE_MANIFEST }: { saved?: boolean; sample?: SampleManifest }) {
  const { markerParagraph, markerText } = sample;
  const [left, right] = markerParagraph.split(markerText);
  const [role, purchase] = right.split(',');
  return (
    <blockquote className={styles.excerpt} lang="en">
      {left}{saved ? <del>{markerText}</del> : <mark>{markerText}</mark>}{role}
      <span className={styles.excerptTail}>,{purchase}</span>…
    </blockquote>
  );
}

function QuoteExcerpt({ quote, applied = false }: { quote: QuoteExample; applied?: boolean }) {
  return (
    <blockquote className={styles.excerpt} data-quote="" lang="en">
      {applied && (
        <span className={styles.glyphs} aria-hidden="true">
          <del>&quot; &quot;</del><ArrowRight size={20} /><strong>{quote.open} {quote.close}</strong>
        </span>
      )}
      <mark>{quote.open}</mark>{quote.words}<mark>{quote.close}</mark>{quote.attribution}…
    </blockquote>
  );
}

function LessonContext({ step, state }: { step: TutorialStep; state: GuideState }) {
  const { t } = useI18n();
  if (step.id === 'inspect' && state.latched > 0) return null;
  if (step.id === 'export' && state.latched > 0) return null;
  const body = <p className={styles.text}>{stepBody(t, step, state)}</p>;
  if (step.id === 'edit' && state.practice === 'open' && !state.latched && state.hasMarker && state.sample !== null) {
    return <>{body}<MarkerExcerpt sample={state.sample} /></>;
  }
  if (step.id === 'quotes' && !state.latched && !state.reviewing && state.quotes) {
    return <>{body}<QuoteExcerpt quote={state.quotes} /></>;
  }
  return body;
}

/** "26 and 27" in the reader's language. */
function pageList(pages: readonly number[], locale: string): string {
  const items = pages.map(String);
  try {
    return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(items);
  } catch {
    return items.join(', ');
  }
}

function LessonResult({ state, compact = false, strip = false, actions }: {
  state: GuideState;
  compact?: boolean;
  strip?: boolean;
  actions: GuideActions;
}) {
  const { t, tp, locale } = useI18n();
  const { result, quotes, breaks, isolatedPages } = state;
  if (!result) return null;
  const spacing = result === 'tutorial.result.endings';
  const { endings, tuneChapter, spacingSeen } = state;
  const replay = spacing ? actions.showOverrides : result === 'tutorial.result.break' ? actions.showLines : undefined;
  const replayLabel = spacing ? t('inspector.tab.overrides') : t('tutorial.showLines');
  const changedQuotes = result === 'tutorial.result.quotes' && quotes;
  const lines = result === 'tutorial.result.break' && breaks;
  const widow = lines && lines.find((issue) => issue.kind === 'widow');
  const orphan = lines && lines.find((issue) => issue.kind === 'orphan');
  const summary = result === 'tutorial.result.impose' && state.sewingSide === null ? t('tutorial.result.omittedFold')
    : result === 'tutorial.result.restored' && isolatedPages?.length
      ? tp('tutorial.result.restoredPages', isolatedPages.length, { pages: pageList(isolatedPages, locale) })
    : lines && !lines.length ? t('inspector.noWidows') : t(result);
  const Container = compact ? 'span' : 'div';
  return (
    <Container role="status" data-testid="tutorial-result" className={styles.result}>
      {widow && <span><strong>{t('tutorial.widow', { page: widow.page })}</strong> {t('tutorial.widowLine')}</span>}
      {orphan && <span><strong>{t('tutorial.orphan', { page: orphan.page })}</strong> {t('tutorial.orphanLine')}</span>}
      {spacing && (
        <>
          {endings ? <span><strong>{t('tutorial.endings.count', { before: endings.before, after: endings.after })}</strong></span>
            : <span>{summary}</span>}
          {tuneChapter && <span>{t('tutorial.endings.tune', {
            action: t('inspector.overrideTune'), chapter: t('tutorial.literal', { text: tuneChapter.title }),
          })}</span>}
          {spacingSeen && <span>{t('tutorial.endings.applied')}</span>}
        </>
      )}
      {!spacing && !widow && !orphan && summary}
      {!compact && state.sample !== null && result === 'tutorial.result.edit' && <MarkerExcerpt sample={state.sample} saved />}
      {!compact && changedQuotes && <QuoteExcerpt quote={quotes} applied />}
      {replay && (
        <QButton variant="ghost" size="xs" icon={<Eye size={14} />}
          testId={spacing ? 'tutorial-show-overrides' : 'tutorial-show-lines'}
          ariaLabel={strip ? replayLabel : undefined} title={strip ? replayLabel : undefined}
          className={styles.replay} onClick={replay}>
          {strip ? undefined : replayLabel}
        </QButton>
      )}
      {actions.redoStep && (
        <QButton variant="ghost" size="xs" icon={<RotateCcw size={14} />} testId="tutorial-redo-step"
          ariaLabel={strip ? t('tutorial.redoStep') : undefined} title={t('tutorial.redoStepTip')}
          className={styles.replay} onClick={actions.redoStep}>
          {strip ? undefined : t('tutorial.redoStep')}
        </QButton>
      )}
    </Container>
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
                <span className={styles.checkLabel}><RowText sample={state.sample} row={row} /></span>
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

function CurrentTask({ step, state, actions, expanded, pin }: {
  step: TutorialStep;
  state: GuideState;
  actions: GuideActions;
  expanded?: boolean;
  pin?: boolean;
}) {
  const { t } = useI18n();
  // The raised guide already owns the instruction or result, including any replay action.
  if (expanded) return <>{t(step.title)}</>;
  if (state.result) return <LessonResult state={state} compact strip={!pin} actions={actions} />;
  const row = step.rows[state.latched];
  if (!row) return <>{t(step.title)}</>;
  return <Instruction row={row} state={state} locate={actions.locate} compact />;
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
      tutorialTarget={ready ? 'next' : 'skip'}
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
  if (state.orientation === 'intro') return <TutorialRemoval intro />;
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
      <QButton variant="primary" size="sm" testId="tutorial-finish-shelf"
        disabled={!actions.bookshelf} onClick={actions.bookshelf}>
        {t('tutorial.finish.shelf')}
      </QButton>
      <QButton variant="ghost" size="sm" testId="tutorial-finish-explore" onClick={actions.done}>
        {t('tutorial.finish.explore')}
      </QButton>
    </>
  );
}

export function FinishCard({ exported }: { exported?: boolean }) {
  const { t } = useI18n();
  return (
    <div className={styles.finish} data-testid="tutorial-finish">
      <Fleuron size={28} strokeWidth={1.5} className={styles.fleuron} />
      <h2 className={styles.title} tabIndex={-1} data-tutorial-title="" data-testid="tutorial-title">
        {t('tutorial.finish.title')}
      </h2>
      {exported && <p className={styles.text}>{t('tutorial.finish.pdf')}</p>}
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
              <OrientationCard stage={state.orientation} touch={state.coarse}
                suspended={state.options === 'tutorialRemove'} />
            ) : (
              <>
                {state.result ? (
                  <LessonResult state={state} actions={actions} />
                ) : (
                  <LessonContext step={step} state={state} />
                )}
                <RowChecklist step={step} state={state} actions={actions} />
              </>
            )}
          </>
        ) : (
          <FinishCard exported={state.exported} />
        )}
      </div>
      <div className={styles.foot} data-finish={step ? undefined : ''} data-intro={state.orientation === 'intro' ? '' : undefined}>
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
      <h2 className={styles.pinTitle} tabIndex={-1} data-tutorial-title="" data-testid="tutorial-title">
        {t(step ? step.title : 'tutorial.finish.title')}
      </h2>
      {step && (
        <div className={styles.pinRow}>
          <span className={styles.pinTask}>
            <CurrentTask step={step} state={state} actions={actions} pin />
          </span>
        </div>
      )}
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
        <span className={styles.stripNav} data-finish={!step ? '' : undefined}>
          {step ? (
            <>
              {!phone && <BackButton state={state} actions={actions} />}
              <NextButton state={state} actions={actions} />
            </>
          ) : (
            <FinishButtons actions={actions} />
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
