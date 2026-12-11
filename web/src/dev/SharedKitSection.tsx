import { useState } from 'react';
import {
  DRAG_HIT_TARGET_PX,
  type OptionsBoundsMap,
  type OptionsSectionDef,
  QBadge,
  QButton,
  QCaseSegmented,
  QCheckbox,
  QCollapsibleSection,
  QInput,
  QOptionsSheet,
  QPreviewStage,
  QSectionHeading,
  QSegmentedControl,
  QSheet,
  QSubGroup,
  QToggleChip,
  type QTextCase,
  useBlurCommitField,
  useDragFrame,
  useSingleFlightDryRun,
} from '@/ui';
import { Layers, Ruler, SlidersHorizontal } from '@/ui/icons';
import styles from './KitchenSink.module.css';

type StageTab = 'chapter' | 'spread' | 'pages';

interface OptionsDemoValues {
  style: 'classic' | 'modern';
  runningHeads: boolean;
  headSizePt: number;
  headCase: 'as_written' | 'small_caps';
  ornamentGlyph: string;
  accentTargets: { headings: boolean; rules: boolean };
}

const OPTIONS_DEMO_BOUNDS: OptionsBoundsMap<OptionsDemoValues> = {
  headSizePt: { min: 6.5, max: 12, default: 8 },
};

export function SharedKitSection() {
  const [stageTab, setStageTab] = useState<StageTab>('chapter');
  const [stagePending, setStagePending] = useState(false);
  const [stageExtra, setStageExtra] = useState(true);
  const [labelSeg, setLabelSeg] = useState<'a' | 'b' | 'c'>('a');
  const [sectionOpen, setSectionOpen] = useState(true);
  const [sheetDemo, setSheetDemo] = useState<'auto' | 'full' | null>(null);
  const [checks, setChecks] = useState<[boolean, boolean]>([true, false]);
  const [textCase, setTextCase] = useState<QTextCase>('small_caps');
  const [chips, setChips] = useState({ headings: true, rules: false });
  const [dragPos, setDragPos] = useState(50);
  const [dragOrigin, setDragOrigin] = useState(50);
  const [dragStatus, setDragStatus] = useState('Idle (drag handle or use Arrow / Shift+Arrow / Home / End)');
  const [optValues, setOptValues] = useState<OptionsDemoValues>({
    style: 'classic',
    runningHeads: true,
    headSizePt: 8,
    headCase: 'small_caps',
    ornamentGlyph: '* * *',
    accentTargets: { headings: true, rules: false },
  });
  const ornamentCommit = useBlurCommitField(
    optValues.ornamentGlyph,
    async (next) => {
      if (!next.trim()) return false;
      setOptValues((prev) => ({ ...prev, ornamentGlyph: next.trim() }));
      return true;
    },
    'Enter at least one visible glyph',
  );
  const optionsDemoSection: OptionsSectionDef<OptionsDemoValues> = {
    id: 'ks-options-demo',
    label: 'QOptionsSheet & QOptionsField (pattern-agnostic sheet)',
    icon: <SlidersHorizontal size={14} aria-hidden="true" />,
    testId: 'ks-options-sheet-demo',
    layout: 'grid',
    items: [
      {
        id: 'style',
        label: 'Sheet style',
        control: 'select',
        testId: 'ks-opt-style',
        options: [
          { value: 'classic', label: 'Classic' },
          { value: 'modern', label: 'Modern' },
        ],
        notePlacement: 'beside',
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
        wide: true,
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
            testId: 'ks-opt-head-size',
          },
          {
            id: 'headCase',
            label: 'Letter case',
            control: 'segment',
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
        control: 'custom',
        wide: true,
        render: () => (
          <QInput
            label="Commit-on-blur glyph (useBlurCommitField)"
            value={ornamentCommit.draft ?? optValues.ornamentGlyph}
            invalid={Boolean(ornamentCommit.error)}
            title={ornamentCommit.error ?? 'Commits on blur or Enter; blank text is rejected.'}
            testId="ks-opt-ornament-glyph"
            onChange={(val) => ornamentCommit.setDraft(val)}
            onBlur={() => void ornamentCommit.commit()}
            onEnter={() => void ornamentCommit.commit()}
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
    ],
  };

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
            <div style={{ padding: '24px 20px', textAlign: 'center', color: 'var(--q-paper-ink)' }}>
              Fixed-height stage body ({stageTab}). Uniform cream paper on lit bench; contrast stays 100% while pending.
            </div>
          </QPreviewStage>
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

          <QSegmentedControl
            label="Labelled QSegmentedControl"
            ariaLabel="Labelled segmented control"
            title="Hover, Tab focus, or long-press to inspect this segmented control tip."
            value={labelSeg}
            onChange={setLabelSeg}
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
              checked={checks[0] && checks[1]}
              indeterminate={checks[0] !== checks[1]}
              testId="ks-checkbox-indeterminate"
              onChange={(next) => setChecks([next, next])}
            />
            <QCheckbox
              label="Ch. 1"
              checked={checks[0]}
              onChange={(next) => setChecks([next, checks[1]])}
            />
            <QCheckbox
              label="Ch. 2"
              checked={checks[1]}
              onChange={(next) => setChecks([checks[0], next])}
            />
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
          <QOptionsSheet
            section={optionsDemoSection}
            values={optValues}
            bounds={OPTIONS_DEMO_BOUNDS}
            onChange={(patch) => setOptValues((prev) => ({ ...prev, ...patch }))}
          />
        </div>
      </div>
    </section>
  );
}
