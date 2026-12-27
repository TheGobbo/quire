import { useState } from 'react';
import { useI18n } from '@/i18n';
import {
  DRAG_HIT_TARGET_PX,
  type OptionsBoundsMap,
  type OptionsSectionDef,
  type OptionsSectionReset,
  QBadge,
  QBlurCommitInput,
  QButton,
  QCaseSegmented,
  QCheckbox,
  QCollapsibleSection,
  QFilename,
  QOptionsDialog,
  QOptionsSheet,
  QBusyCard,
  QPreviewStage,
  QPreviewError,
  QSectionHeading,
  QSegmentedControl,
  QSheet,
  QSubGroup,
  QToggleChip,
  type QDialogDirtyGuard,
  type QTextCase,
  useBlurCommitField,
  useDragFrame,
  useOptionsDialogActions,
  useSingleFlightDryRun,
  useRangeSelection,
} from '@/ui';
import { QSuggestionInput } from '@/ui/QSuggestionInput';
import { Layers, Ruler, SlidersHorizontal } from '@/ui/icons';
import styles from './KitchenSink.module.css';

type StageTab = 'chapter' | 'spread' | 'pages';
/** The options dialog's drawings: two figures and a long list that scrolls inside the stage. */
type OptionsDemoView = 'chapter' | 'spread' | 'list';

interface OptionsDemoValues {
  style: 'classic' | 'modern';
  runningHeads: boolean;
  headSizePt: number;
  headCase: 'as_written' | 'small_caps';
  ornamentGlyph: string;
  accentTargets: { headings: boolean; rules: boolean };
  client: 'codex' | 'antigravity' | 'claude' | 'json';
}

const OPTIONS_DEMO_BOUNDS: OptionsBoundsMap<OptionsDemoValues> = {
  headSizePt: { min: 6.5, max: 12, default: 8 },
};

const OPTIONS_DEMO_DEFAULTS: OptionsDemoValues = {
  style: 'classic',
  runningHeads: true,
  headSizePt: 8,
  headCase: 'small_caps',
  ornamentGlyph: '* * *',
  accentTargets: { headings: true, rules: false },
  client: 'codex',
};

/**
 * A preview figure's own buttons, like the Signatures map's PDF rows: each press leaves through the
 * options dialog's guard, so a refused draft asks first.
 */
function GuardedListRows({ onPress }: { onPress: (row: number) => void }) {
  const { requestGuard } = useOptionsDialogActions();
  return (
    <div role="list" aria-label="Signatures" className={styles.stageList} data-testid="ks-opt-list">
      {Array.from({ length: 40 }, (_, i) => (
        <div key={i} role="listitem" className={styles.stageListRow}>
          <span>Signature {i + 1}</span>
          <QButton
            variant="secondary"
            size="xs"
            testId={`ks-opt-list-row-${i + 1}`}
            onClick={() => requestGuard(() => onPress(i + 1))}
          >
            PDF
          </QButton>
        </div>
      ))}
    </div>
  );
}

export function SharedKitSection() {
  const { t } = useI18n();
  const [stageTab, setStageTab] = useState<StageTab>('chapter');
  const [stagePending, setStagePending] = useState(false);
  const [stageError, setStageError] = useState(false);
  const [stageExtra, setStageExtra] = useState(true);
  const [draft, setDraft] = useState('');
  const [labelSeg, setLabelSeg] = useState<'a' | 'b' | 'c'>('a');
  const [sectionOpen, setSectionOpen] = useState(true);
  const [sheetDemo, setSheetDemo] = useState<'auto' | 'full' | null>(null);
  const [optionsDialogOpen, setOptionsDialogOpen] = useState(false);
  const [optionsRailMode, setOptionsRailMode] = useState<'sections' | 'subjects'>('sections');
  const [optionsStartView, setOptionsStartView] = useState<OptionsDemoView | undefined>(undefined);
  const [listPressed, setListPressed] = useState<number | null>(null);
  const [demoSubjectId, setDemoSubjectId] = useState<string>('title');
  const chapters = [1, 2, 3, 4];
  const [checks, setChecks] = useState(new Set([1]));
  const { range, resetAnchor } = useRangeSelection(chapters);
  const [textCase, setTextCase] = useState<QTextCase>('small_caps');
  const [chips, setChips] = useState({ headings: true, rules: false });
  const [dragPos, setDragPos] = useState(50);
  const [dragOrigin, setDragOrigin] = useState(50);
  const [dragStatus, setDragStatus] = useState('Idle (drag handle or use Arrow / Shift+Arrow / Home / End)');
  const [optValues, setOptValues] = useState<OptionsDemoValues>(OPTIONS_DEMO_DEFAULTS);
  const ornamentCommit = useBlurCommitField(
    optValues.ornamentGlyph,
    async (next) => {
      if (!next.trim()) return false;
      setOptValues((prev) => ({ ...prev, ornamentGlyph: next.trim() }));
      return true;
    },
    'Enter at least one visible glyph',
  );
  // A refused glyph holds Close and every action that leaves the dialog, as the Studio dialogs do.
  const ornamentGuard: QDialogDirtyGuard = {
    dirty: Boolean(ornamentCommit.error),
    message: t('dialog.unsavedChanges'),
    keepLabel: t('dialog.keepEditing'),
    discardLabel: t('common.discard'),
    onDiscard: ornamentCommit.cancel,
  };
  const optionsDemoSection: OptionsSectionDef<OptionsDemoValues, 'heading' | 'heads', OptionsDemoView> = {
    id: 'ks-options-demo',
    label: 'QOptionsSheet & QOptionsField (property sheet, in-row cut)',
    icon: <SlidersHorizontal size={14} aria-hidden="true" />,
    testId: 'ks-options-sheet-demo',
    view: 'chapter',
    items: [
      {
        id: 'style',
        label: 'Sheet style',
        control: 'select',
        part: 'heading',
        testId: 'ks-opt-style',
        options: [
          { value: 'classic', label: 'Classic Editorial Centered Ornament' },
          { value: 'modern', label: 'Modern Flush-Left' },
        ],
        notePlacement: 'below',
        note: () => ({
          text: 'Reads bounds from ContractBounds',
          tip: 'Numeric fields inherit min/max from the bounds map without hardcoding literals.',
          testId: 'ks-opt-style-note',
        }),
      },
      {
        id: 'runningHeads',
        label: 'Running heads',
        control: 'switch',
        part: 'heads',
        view: 'spread',
        testId: 'ks-opt-running-heads',
        subLabel: 'Running head typography',
        subTestId: 'ks-opt-running-heads-sub',
        subOff: (v) =>
          v.runningHeads
            ? false
            : {
                text: 'Turn on Running heads to edit these settings',
                tip: 'An off parent disables every sub-setting and states the reason once.',
                testId: 'ks-opt-running-heads-off-reason',
              },
        sub: [
          {
            id: 'headSizePt',
            label: 'Font size',
            control: 'number',
            step: 0.5,
            unit: 'pt',
            part: 'heads',
            view: 'spread',
            testId: 'ks-opt-head-size',
          },
          {
            id: 'headCase',
            label: 'Letter case',
            control: 'segment',
            part: 'heads',
            view: 'spread',
            testId: 'ks-opt-head-case',
            options: [
              { value: 'as_written', label: 'As written' },
              { value: 'small_caps', label: 'Small caps' },
            ],
          },
        ],
      },
      {
        id: 'ornamentGlyph',
        label: 'Scene break glyph',
        control: 'custom',
        render: () => (
          <QBlurCommitInput
            field={ornamentCommit}
            committedValue={optValues.ornamentGlyph}
            ariaLabel="Commit-on-blur glyph (QBlurCommitInput)"
            title="Commits on blur or Enter; blank text is refused and held by the dialog guard."
            testId="ks-opt-ornament-glyph"
            errorTestId="ks-opt-ornament-glyph-error"
          />
        ),
      },
      {
        id: 'accentTargets',
        label: 'Apply ink to',
        control: 'chips',
        wide: true,
        chips: [
          {
            id: 'headings',
            label: 'Headings',
            pressed: (v) => v.accentTargets.headings,
            part: 'heading',
            testId: 'ks-opt-chip-headings',
            onToggle: (headings) =>
              setOptValues((prev) => ({
                ...prev,
                accentTargets: { ...prev.accentTargets, headings },
              })),
          },
          {
            id: 'rules',
            label: 'Rules',
            pressed: (v) => v.accentTargets.rules,
            testId: 'ks-opt-chip-rules',
            onToggle: (rules) =>
              setOptValues((prev) => ({
                ...prev,
                accentTargets: { ...prev.accentTargets, rules },
              })),
          },
        ],
      },
      {
        id: 'note',
        label: 'An info row spans the sheet on the card surface, with no status hue. It holds no setting.',
        control: 'info',
        testId: 'ks-opt-info',
      },
      {
        id: 'client',
        label: t('settings.mcpClient'),
        control: 'segment',
        testId: 'ks-opt-client',
        options: [
          { value: 'codex', label: t('settings.mcpProviderCodex') },
          { value: 'antigravity', label: t('settings.mcpProviderAntigravity') },
          { value: 'claude', label: t('settings.mcpProviderClaude') },
          { value: 'json', label: t('settings.mcpProviderJson') },
        ],
      },
    ],
  };

  // Each section resets only its own settings, as the Studio dialogs do through the core.
  const demoSectionReset = (keys: readonly (keyof OptionsDemoValues)[]): OptionsSectionReset => ({
    atDefaults: keys.every(
      (key) => JSON.stringify(optValues[key]) === JSON.stringify(OPTIONS_DEMO_DEFAULTS[key]),
    ),
    onReset: () =>
      setOptValues((prev) => ({
        ...prev,
        ...Object.fromEntries(keys.map((key) => [key, OPTIONS_DEMO_DEFAULTS[key]])),
      })),
  });
  const optionsDialogSections: readonly OptionsSectionDef<
    OptionsDemoValues,
    'heading' | 'heads',
    OptionsDemoView
  >[] = [
    {
      id: 'opener',
      label: 'Chapter Opener',
      view: 'chapter',
      items: [optionsDemoSection.items[0], optionsDemoSection.items[2], optionsDemoSection.items[3]],
      reset: demoSectionReset(['style', 'ornamentGlyph', 'accentTargets']),
    },
    {
      id: 'heads',
      label: 'Running Heads',
      view: 'spread',
      items: [optionsDemoSection.items[1]],
      reset: demoSectionReset(['runningHeads', 'headSizePt', 'headCase']),
    },
  ];

  const dryRun = useSingleFlightDryRun<number, { value: number; state_version: number }>({
    execute: (n) =>
      new Promise((resolve) => {
        window.setTimeout(() => resolve({ value: n, state_version: n }), 500);
      }),
  });

  const { dragging, dragProps } = useDragFrame({
    axis: 'x',
    onDragStart: () => {
      setDragOrigin(dragPos);
      setDragStatus('Dragging... press Escape to cancel');
    },
    onDragMove: ({ dx }) => {
      const next = Math.max(0, Math.min(100, Math.round(dragOrigin + dx / 2)));
      setDragPos(next);
    },
    onDragEnd: () => {
      setDragStatus(`Committed position ${dragPos}%`);
    },
    onDragCancel: () => {
      setDragPos(dragOrigin);
      setDragStatus(`Cancelled and restored ${dragOrigin}%`);
    },
    onStep: (dx, _dy, { coarse }) => {
      const step = coarse ? 10 : 1;
      setDragPos((prev) => {
        const next = Math.max(0, Math.min(100, prev + dx * step));
        setDragStatus(`Stepped to ${next}% (${coarse ? '10x' : '1x'})`);
        return next;
      });
    },
    onJump: (edge) => {
      const next = edge === 'start' ? 0 : 100;
      setDragPos(next);
      setDragStatus(`Jumped to ${next}%`);
    },
  });

  return (
    <section id="shared-kit" className={styles.card} data-testid="ks-shared-kit">
      <div className={styles.sectionHeaderRow}>
        <QSectionHeading
          as="h2"
          ruled
          label="Shared UI Kit (DA-10)"
          className={styles.sectionHeaderGrow}
          badge={<QBadge tone="accent">Wave 3</QBadge>}
        />
        <span className={styles.kickerNote}>
          QOptionsSheet · QOptionsField · useBlurCommitField · QPreviewStage · QSheet · QCheckbox indeterminate · QSubGroup · QCaseSegmented · QToggleChip · useDragFrame · useSingleFlightDryRun · QSectionHeading · QCollapsibleSection
        </span>
      </div>

      <div className={styles.patternGrid}>
        <div className={styles.patternBox}>
          <QSectionHeading
            label="QPreviewStage (fixed height, 400ms corner spinner, zero dim)"
            icon={<Layers size={14} aria-hidden="true" />}
            badge={<QBadge tone="accent">DA-10</QBadge>}
            ruled
          />
          <div className={styles.chipRow}>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-stage-toggle-pending"
              onClick={() => setStagePending((p) => !p)}
            >
              {stagePending ? 'Stop pending' : 'Simulate pending (400ms spinner)'}
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              busy={dryRun.pending}
              reserveBusyWidth
              testId="ks-dry-run-trigger"
              onClick={() => dryRun.run((dryRun.stateVersion ?? 0) + 1)}
            >
              Run Single-Flight Dry Run
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-stage-toggle-extra"
              onClick={() => setStageExtra((v) => !v)}
            >
              {stageExtra ? 'Hide cornerExtra' : 'Show cornerExtra'}
            </QButton>
            <QBadge tone="neutral" testId="ks-dry-run-state">
              {dryRun.data ? `v${dryRun.stateVersion}` : 'idle'}
            </QBadge>
            <QButton variant="secondary" size="xs" onClick={() => setStageError(true)}>
              Simulate failed preview
            </QButton>
          </div>

          <QPreviewStage
            testId="ks-preview-stage"
            paper
            pending={stagePending || dryRun.pending}
            pendingLabel="Updating preview"
            cornerExtra={
              stageExtra ? (
                <QBadge tone="neutral" testId="ks-stage-corner-extra">
                  Not printed
                </QBadge>
              ) : undefined
            }
            viewSwitch={{
              value: stageTab,
              onChange: setStageTab,
              ariaLabel: 'Preview stage view',
              testId: 'ks-stage-view-switch',
              options: [
                { value: 'chapter', label: 'Chapter' },
                { value: 'spread', label: 'Body Spread' },
                { value: 'pages', label: 'Pages' },
              ],
            }}
            headerEnd={
              <QBadge
                tone="neutral"
                focusable
                title="Focus or long-press (450ms) this badge to open its tip via HoverTipLayer."
                testId="ks-focus-tip-badge"
              >
                Not to scale
              </QBadge>
            }
            reasonSlot={
              <span className="q-mono" data-testid="ks-stage-reason">
                View: {stageTab} · pending: {String(stagePending || dryRun.pending)}
              </span>
            }
          >
            {stageError ? (
              <QPreviewError message="Preview unavailable" retryLabel="Refresh" onRetry={() => setStageError(false)} />
            ) : (
              <div style={{ padding: '24px 20px', textAlign: 'center', color: 'var(--q-paper-ink)' }}>
                Fixed-height stage body ({stageTab}). Uniform cream paper on lit bench; contrast stays 100% while pending.
              </div>
            )}
          </QPreviewStage>
          <QBusyCard label="Loading chapters…" />
        </div>

        <div className={styles.patternBox}>
          <QSectionHeading
            label="useDragFrame, Labelled Segmented & Collapsible Section"
            icon={<Ruler size={14} aria-hidden="true" />}
            badge={
              <QBadge tone="neutral">
                hit {DRAG_HIT_TARGET_PX.fine}/{DRAG_HIT_TARGET_PX.coarse}px
              </QBadge>
            }
            ruled
          />

          <QSuggestionInput value={draft} onChange={setDraft} suggestions={['press', 'proof', 'print']}
            label={t('words.custom')} listLabel={t('words.suggestions')} showLabel={t('words.showSuggestions')}
            hideLabel={t('words.hideSuggestions')} testId="ks-suggestion" />
          <QSegmentedControl
            label="Labelled QSegmentedControl"
            ariaLabel="Labelled segmented control"
            title="Hover, Tab focus, or long-press to inspect this segmented control tip."
            value={labelSeg}
            onChange={setLabelSeg}
            held={stagePending || dryRun.pending}
            testId="ks-labelled-segmented"
            options={[
              { value: 'a', label: 'Balanced' },
              { value: 'b', label: 'Uniform' },
              { value: 'c', label: 'Custom' },
            ]}
          />

          <div
            style={{
              position: 'relative',
              height: 44,
              border: '1px solid var(--q-border-subtle)',
              borderRadius: 'var(--q-radius-sm)',
              background: 'var(--q-bg-surface-subtle)',
              display: 'flex',
              alignItems: 'center',
              paddingInline: 12,
            }}
          >
            <div
              role="slider"
              tabIndex={0}
              aria-label="Direct manipulation handle"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={dragPos}
              data-testid="ks-drag-handle"
              data-q-tip="Drag, Arrow (1x), Shift+Arrow (10x), Home/End, Escape to cancel."
              {...dragProps}
              style={{
                position: 'absolute',
                left: `calc(${dragPos}% - 12px)`,
                width: DRAG_HIT_TARGET_PX.fine,
                height: 36,
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                cursor: 'ew-resize',
                touchAction: 'none',
              }}
            >
              <span
                style={{
                  width: 10,
                  height: 22,
                  borderRadius: 'var(--q-radius-sm)',
                  border: '1px solid var(--q-accent)',
                  background: dragging ? 'var(--q-accent)' : 'var(--q-bg-surface)',
                }}
              />
            </div>
          </div>
          <span className="q-mono" data-testid="ks-drag-status">
            {dragStatus}
          </span>

          <QFilename name="Garamond-Old-Style-Optical-Print-Italic-Original-Cut-Edition-2026-v4.3.2.ttf" />

          <QCollapsibleSection
            id="ks-demo"
            title="Collapsible Panel Section"
            open={sectionOpen}
            onToggle={() => setSectionOpen((o) => !o)}
            countSlot={<QBadge tone="warn">3</QBadge>}
            headTestId="ks-collapsible-head"
            bodyTestId="ks-collapsible-body"
          >
            <span style={{ fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)' }}>
              Shared sticky collapsible section head with fixed 32px count badge slot.
            </span>
          </QCollapsibleSection>

          <QSectionHeading label="QSubGroup · QCaseSegmented · QToggleChip" ruled />
          <QSubGroup label="Title" testId="ks-sub-group">
            <QCaseSegmented
              label="Case"
              ariaLabel="Title case"
              caseLabels={{ asWritten: 'As written', uppercase: 'Uppercase', smallCaps: 'Small caps' }}
              value={textCase}
              onChange={setTextCase}
              testId="ks-case-segmented"
            />
            <div className={styles.chipRow}>
              <QToggleChip
                label="Headings"
                pressed={chips.headings}
                swatch="#8B2626"
                testId="ks-toggle-chip"
                onChange={(headings) => setChips((c) => ({ ...c, headings }))}
              />
              <QToggleChip
                label="Rules & ornaments"
                pressed={chips.rules}
                swatch="#8B2626"
                onChange={(rules) => setChips((c) => ({ ...c, rules }))}
              />
              <QToggleChip label="Italic" glyph={<em>I</em>} pressed onChange={() => undefined} />
              <QToggleChip label="Disabled" pressed={false} disabled title="Pick an ink to apply it" onChange={() => undefined} />
            </div>
          </QSubGroup>

          <QSectionHeading label="QCheckbox (indeterminate) & QSheet" ruled />
          <div className={styles.chipRow}>
            <QCheckbox
              label="All chapters"
              checked={checks.size === chapters.length}
              indeterminate={checks.size > 0 && checks.size < chapters.length}
              testId="ks-checkbox-indeterminate"
              onChange={(next) => {
                resetAnchor();
                setChecks(new Set(next ? chapters : []));
              }}
            />
            {chapters.map((id) => (
              <QCheckbox
                key={id}
                label={'Ch. ' + id}
                testId={'ks-range-' + id}
                checked={checks.has(id)}
                onChange={(next, meta) => setChecks(range(id, next, meta).update)}
              />
            ))}
          </div>
          <div className={styles.chipRow}>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-sheet-auto"
              onClick={() => setSheetDemo('auto')}
            >
              Open QSheet (auto)
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-sheet-full"
              onClick={() => setSheetDemo('full')}
            >
              Open QSheet (full)
            </QButton>
          </div>

          <QSheet
            open={sheetDemo !== null}
            size={sheetDemo ?? 'auto'}
            layer="modal"
            onOpenChange={(open) => {
              if (!open) setSheetDemo(null);
            }}
            title={sheetDemo === 'full' ? 'Full-height QSheet' : 'Auto-height QSheet'}
            testId="ks-demo-sheet"
            footer={
              <QButton variant="primary" size="sm" onClick={() => setSheetDemo(null)}>
                Done
              </QButton>
            }
          >
            <p style={{ margin: 0, fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)' }}>
              Shared phone sheet primitive with 48px header, scrollable body cue, 56px footer, and
              Escape / Back dismissal.
            </p>
          </QSheet>
        </div>

        <div className={`${styles.patternBox} ${styles.patternBoxFull}`}>
          <div className={styles.chipRow}>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-options-dialog"
              onClick={() => {
                setOptionsRailMode('sections');
                setOptionsStartView(undefined);
                setOptionsDialogOpen(true);
              }}
            >
              Open QOptionsDialog (Sections)
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-options-list"
              onClick={() => {
                setOptionsRailMode('sections');
                setOptionsStartView('list');
                setOptionsDialogOpen(true);
              }}
            >
              Open QOptionsDialog (scrolling list stage)
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-options-subjects"
              onClick={() => {
                setOptionsRailMode('subjects');
                setOptionsStartView(undefined);
                setOptionsDialogOpen(true);
              }}
            >
              Open QOptionsDialog (Subjects rail)
            </QButton>
          </div>
          <QOptionsSheet
            section={optionsDemoSection}
            values={optValues}
            bounds={OPTIONS_DEMO_BOUNDS}
            onChange={(patch) => setOptValues((prev) => ({ ...prev, ...patch }))}
          />
          <QOptionsDialog
            open={optionsDialogOpen}
            onOpenChange={setOptionsDialogOpen}
            title={
              optionsRailMode === 'subjects'
                ? 'Options Dialog Showcase (Subjects Rail)'
                : 'Options Dialog Showcase'
            }
            testId="ks-options-dialog"
            sections={optionsDialogSections}
            initialView={optionsStartView}
            values={optValues}
            bounds={OPTIONS_DEMO_BOUNDS}
            onChange={(patch) => setOptValues((prev) => ({ ...prev, ...patch }))}
            dirtyGuard={ornamentGuard}
            sideNotice={
              optionsRailMode === 'subjects' ? (
                <QBadge tone="neutral">Editing subject: {demoSubjectId}</QBadge>
              ) : undefined
            }
            subjects={
              optionsRailMode === 'subjects'
                ? {
                    label: 'Demo pages',
                    tabsLabel: 'Page controls',
                    activeId: demoSubjectId,
                    onSelect: setDemoSubjectId,
                    items: () => [
                      { id: 'title', label: 'Title page', group: 'Front', testId: 'ks-subj-title' },
                      { id: 'contents', label: 'Contents', group: 'Front', testId: 'ks-subj-toc' },
                      { id: 'end', label: 'End page', group: 'Back', off: true, testId: 'ks-subj-end' },
                    ],
                  }
                : undefined
            }
            preview={{
              ariaLabel: 'Showcase preview',
              views: [
                { id: 'chapter', label: 'Chapter' },
                { id: 'spread', label: 'Body Spread' },
                { id: 'list', label: 'List', testId: 'ks-opt-view-list' },
              ],
              render: ({ view, values: v, activePart, linkPartProps }) => view === 'list' ? {
                // A list longer than the stage scrolls inside it, under a scroll cue.
                scroll: true,
                head: (
                  <span className={styles.stageListHead} data-testid="ks-opt-list-head">
                    40 signatures · the head stays above the rows
                  </span>
                ),
                caption: `Pressed: ${listPressed ?? 'none'}`,
                figure: <GuardedListRows onPress={setListPressed} />,
              } : ({
                notToScale: true,
                notToScaleLabel: 'Not to scale',
                notToScaleTip: 'Schematic preview showing linked part state.',
                caption: `View: ${view} · Style: ${v.style} · Linked part: ${activePart ?? 'none'}`,
                figure: (
                  <div
                    style={{
                      padding: '24px 28px',
                      background: 'var(--q-bg-paper)',
                      color: 'var(--q-paper-ink)',
                      boxShadow: 'var(--q-shadow-paper-bench)',
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 12,
                      minWidth: 220,
                    }}
                  >
                    <div
                      {...linkPartProps('heads')}
                      style={{
                        fontSize: `${v.headSizePt}pt`,
                        opacity: v.runningHeads ? 1 : 0.35,
                        cursor: 'pointer',
                        outline:
                          activePart === 'heads'
                            ? '2px solid var(--q-figure-accent)'
                            : 'none',
                      }}
                    >
                      Running Head ({v.headCase})
                    </div>
                    <div
                      {...linkPartProps('heading')}
                      style={{
                        fontFamily: 'var(--q-font-serif)',
                        fontSize: 18,
                        fontWeight: 700,
                        cursor: 'pointer',
                        outline:
                          activePart === 'heading'
                            ? '2px solid var(--q-figure-accent)'
                            : 'none',
                      }}
                    >
                      Chapter One ({v.style})
                    </div>
                  </div>
                ),
              }),
            }}
            footer={{
              reset: {
                label: (section) => t('common.resetSection', { section }),
                compactLabel: t('common.reset'),
                testId: 'ks-opt-dialog-reset',
              },
              closeLabel: 'Close',
              closeTestId: 'ks-opt-dialog-close',
            }}
          />
        </div>
      </div>
    </section>
  );
}
