import { ChevronRight, Trash2 } from '@/ui/icons';
import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { PhysicalSplitSpec, StructureReport } from '@/client/types';
import { collectLeafNodes, type LeafNodeEntry } from '@/state/structureTree';
import { useDirtyForm, useDirtyGuard } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  flushFocusedNumberInput,
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QNumberInput,
  QWindowedList,
  useMediaQuery,
} from '@/ui';
import styles from '@/components/studio.module.css';

// mirrors crates/quire-core/src/command.rs (AutoSplit default target_pages)
export const DEFAULT_TARGET_PAGES = 300;

/**
 * Physical split dialogs, opened from the Structure ribbon or from canvas guidance
 * (oversize volumes). Mounted once at the Studio root and driven by `studioStore`.
 */
export function SplitDialogs() {
  const { structure, autoSplitRequest, explicitSplitsOpen } = useStudioShallow((s) => ({
    structure: s.structure,
    autoSplitRequest: s.autoSplitRequest,
    explicitSplitsOpen: s.explicitSplitsOpen,
  }));
  if (!structure) return null;
  return (
    <>
      {autoSplitRequest && (
        <AutoSplitDialog structure={structure} suggestedPages={autoSplitRequest.targetPages} />
      )}
      {explicitSplitsOpen &&
        (structure.tree_truncated ? (
          <ExplicitSplitsLoading />
        ) : (
          <ExplicitSplitsDialog structure={structure} />
        ))}
    </>
  );
}

interface AutoSplitForm {
  targetPages: number;
  /** A page count is still being typed in the number input. */
  targetPagesPending: boolean;
  titlePrefix: string;
  subtitlePattern: string;
  respectContainers: boolean;
}

function autoSplitDiffers(values: AutoSplitForm, initial: AutoSplitForm): boolean {
  return (
    values.targetPagesPending ||
    values.targetPages !== initial.targetPages ||
    values.titlePrefix !== initial.titlePrefix ||
    values.subtitlePattern !== initial.subtitlePattern ||
    values.respectContainers !== initial.respectContainers
  );
}

function AutoSplitDialog({
  structure,
  suggestedPages,
}: {
  structure: StructureReport;
  suggestedPages?: number;
}) {
  const { t } = useI18n();
  const { autoSplitVolumes, closeAutoSplit } = useStudioShallow((s) => ({
    autoSplitVolumes: s.autoSplitVolumes,
    closeAutoSplit: s.closeAutoSplit,
  }));
  const [start] = useState<AutoSplitForm>(() => ({
    targetPages: Math.min(1200, Math.max(24, Math.round(suggestedPages ?? DEFAULT_TARGET_PAGES))),
    targetPagesPending: false,
    titlePrefix: structure.title,
    subtitlePattern: t('structure.subtitlePatternDefault'),
    respectContainers: false,
  }));
  const form = useDirtyForm(start, autoSplitDiffers);
  const { values, update } = form;
  const dirtyGuard = useDirtyGuard(form.dirty, undefined, form.isDirty);
  const [applying, setApplying] = useState(false);

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) closeAutoSplit();
      }}
      title={t('structure.autoSplitTitle')}
      description={t('structure.autoSplitHint')}
      testId="auto-split-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.formRow} style={{ justifyContent: 'flex-end', gap: 8, width: '100%' }}>
          <QButton variant="secondary" onClick={requestClose}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            busy={applying}
            testId="confirm-auto-split"
            onClick={async () => {
              if (applying) return;
              // A page count still being typed commits here, so read the form after the flush.
              flushFocusedNumberInput(document.querySelector('[data-testid="auto-split-dialog"]'));
              const draft = form.read();
              setApplying(true);
              let ok = false;
              try {
                ok = await autoSplitVolumes({
                  targetPages: draft.targetPages,
                  titlePrefix: draft.titlePrefix.trim() || undefined,
                  subtitlePattern: draft.subtitlePattern.trim() || undefined,
                  respectContainers: draft.respectContainers,
                });
              } finally {
                if (ok) closeAutoSplit();
                else setApplying(false);
              }
            }}
          >
            {t('common.apply')}
          </QButton>
        </div>
      )}
    >
      <div className={styles.formGrid}>
        <QNumberInput
          label={t('structure.targetPages')}
          value={values.targetPages}
          min={24}
          max={1200}
          step={16}
          integer
          unit={t('unit.pages')}
          testId="auto-split-target-pages"
          onChange={(targetPages) => update((prev) => ({ ...prev, targetPages }))}
          onPendingChange={(targetPagesPending) =>
            update((prev) => ({ ...prev, targetPagesPending }))
          }
        />
        <QInput
          label={t('structure.subtitlePattern')}
          value={values.subtitlePattern}
          placeholder={t('structure.subtitlePatternDefault')}
          testId="auto-split-subtitle-pattern"
          onChange={(subtitlePattern) => update((prev) => ({ ...prev, subtitlePattern }))}
        />
      </div>
      <QInput
        label={t('structure.titlePrefix')}
        value={values.titlePrefix}
        testId="auto-split-title-prefix"
        onChange={(titlePrefix) => update((prev) => ({ ...prev, titlePrefix }))}
      />
      <QCheckbox
        label={t('structure.respectContainers')}
        title={t('structure.respectContainersHint')}
        checked={values.respectContainers}
        testId="auto-split-respect-containers"
        onChange={(respectContainers) => update((prev) => ({ ...prev, respectContainers }))}
      />
    </QDialog>
  );
}

/**
 * The tree window holds only the first 200 top-level nodes. Load every chapter before the
 * editor opens, so the picker and reading order cover the whole book.
 */
function ExplicitSplitsLoading() {
  const { t } = useI18n();
  const { loadAllTreeNodes, setExplicitSplitsOpen } = useStudioShallow((s) => ({
    loadAllTreeNodes: s.loadAllTreeNodes,
    setExplicitSplitsOpen: s.setExplicitSplitsOpen,
  }));
  useEffect(() => {
    let live = true;
    void loadAllTreeNodes().then((report) => {
      // On failure the store reports the error; never open an editor that would drop chapters.
      if (live && (!report || report.tree_truncated)) setExplicitSplitsOpen(false);
    });
    return () => {
      live = false;
    };
  }, [loadAllTreeNodes, setExplicitSplitsOpen]);
  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) setExplicitSplitsOpen(false);
      }}
      title={t('structure.explicitTitle')}
      size="lg"
      testId="explicit-splits-dialog"
    >
      <div className={styles.optHint} role="status" data-testid="explicit-splits-loading">
        {t('pane.loadingChapters')}
      </div>
    </QDialog>
  );
}

interface DraftSplit {
  key: number;
  title: string;
  subtitle: string;
  author_line: string;
  nodeIds: number[];
}

function draftsFromStructure(structure: StructureReport): DraftSplit[] {
  const leafEntries = collectLeafNodes(structure.tree);
  const allLeaves = leafEntries.map((e) => e.node.id);
  const boilerplate = new Set(structure.boilerplate_candidates.map((b) => b.node_id));
  return structure.volumes.map((v, idx) => {
    let ids: number[];
    if (v.node_ids && v.node_ids.length > 0) {
      ids = [...v.node_ids];
    } else {
      const startIdx = v.first_node ? allLeaves.indexOf(v.first_node) : 0;
      const endIdx = v.last_node ? allLeaves.indexOf(v.last_node) : allLeaves.length - 1;
      ids = startIdx >= 0 && endIdx >= startIdx ? allLeaves.slice(startIdx, endIdx + 1) : [];
      const withoutBoilerplate = ids.filter((id) => !boilerplate.has(id));
      if (v.node_count === withoutBoilerplate.length && withoutBoilerplate.length < ids.length) {
        ids = withoutBoilerplate;
      }
    }
    return {
      key: idx + 1,
      title: v.title,
      subtitle: v.subtitle ?? '',
      author_line: v.author_line ?? structure.authors[0] ?? '',
      nodeIds: ids,
    };
  });
}

function draftSplitsDiffer(drafts: DraftSplit[], initial: DraftSplit[]): boolean {
  return (
    drafts.length !== initial.length ||
    drafts.some((split, i) => {
      const was = initial[i];
      return (
        split.title !== was.title ||
        split.subtitle !== was.subtitle ||
        split.author_line !== was.author_line ||
        split.nodeIds.join(',') !== was.nodeIds.join(',')
      );
    })
  );
}

/** First reason the drafted books cannot be applied, or `null`. */
function splitsValidationError(
  draftSplits: DraftSplit[],
  orderIndex: Map<number, number>,
  t: ReturnType<typeof useI18n>['t'],
): string | null {
  if (draftSplits.length === 0) return t('structure.splitsNeedOne');
  for (let i = 0; i < draftSplits.length; i++) {
    if (draftSplits[i].nodeIds.length === 0) {
      return t('structure.splitsEmptyBook', { n: i + 1 });
    }
  }
  let prevMax = -1;
  let prevVolNum = 0;
  for (let i = 0; i < draftSplits.length; i++) {
    const positions = draftSplits[i].nodeIds
      .map((id) => orderIndex.get(id))
      .filter((p): p is number => p !== undefined);
    if (positions.length === 0) continue;
    const minP = Math.min(...positions);
    const maxP = Math.max(...positions);
    if (prevMax >= 0 && minP < prevMax) {
      return t('structure.splitsOutOfOrder', { n: i + 1, prev: prevVolNum });
    }
    prevMax = maxP;
    prevVolNum = i + 1;
  }
  return null;
}

/** One chapter row in a picker: a 28px row plus the 2px gap below it (see `.nodePickerRowFixed`). */
const PICKER_ROW_HEIGHT = 30;
const COARSE_PICKER_ROW_HEIGHT = 42;

type SplitPatch = Partial<Pick<DraftSplit, 'title' | 'subtitle' | 'author_line'>>;

/**
 * Edits every physical book at once. Only the open book card mounts its chapter list, and that
 * list mounts only the rows in view, so a book of thousands of chapters stays responsive. Each
 * card is memoised: typing in one card does not re-render the others.
 */
function ExplicitSplitsDialog({ structure }: { structure: StructureReport }) {
  const { t } = useI18n();
  const { activeVolumeId, setPhysicalSplits, setExplicitSplitsOpen } = useStudioShallow((s) => ({
    activeVolumeId: s.activeVolumeId,
    setPhysicalSplits: s.setPhysicalSplits,
    setExplicitSplitsOpen: s.setExplicitSplitsOpen,
  }));
  const nextKeyRef = useRef(structure.volumes.length + 1);
  const [initialDrafts] = useState(() => draftsFromStructure(structure));
  const form = useDirtyForm(initialDrafts, draftSplitsDiffer);
  const { values: draftSplits, update: setDraftSplits } = form;
  const dirtyGuard = useDirtyGuard(form.dirty, undefined, form.isDirty);
  const [applying, setApplying] = useState(false);
  // Open the active book's card first so the binder keeps context when editing splits.
  const [expandedKey, setExpandedKey] = useState<number | null>(() => {
    const activeIdx = structure.volumes.findIndex((v) => v.volume_id === activeVolumeId);
    return activeIdx >= 0 ? activeIdx + 1 : 1;
  });
  const close = () => setExplicitSplitsOpen(false);

  const leafEntries = useMemo(() => collectLeafNodes(structure.tree), [structure.tree]);
  const boilerplateSet = useMemo(
    () => new Set(structure.boilerplate_candidates.map((b) => b.node_id)),
    [structure.boilerplate_candidates],
  );
  const orderIndex = useMemo(
    () => new Map(leafEntries.map((e, i) => [e.node.id, i])),
    [leafEntries],
  );

  const sortIds = useCallback(
    (ids: number[]) =>
      Array.from(new Set(ids)).sort((a, b) => (orderIndex.get(a) ?? 0) - (orderIndex.get(b) ?? 0)),
    [orderIndex],
  );

  const ownerByNode = useMemo(() => {
    const map = new Map<number, number>();
    draftSplits.forEach((s, volIdx) => {
      for (const nid of s.nodeIds) map.set(nid, volIdx);
    });
    return map;
  }, [draftSplits]);

  const unassignedIds = useMemo(
    () => leafEntries.map((e) => e.node.id).filter((id) => !ownerByNode.has(id)),
    [leafEntries, ownerByNode],
  );
  const unassignedNonBoilerplate = useMemo(
    () => unassignedIds.filter((id) => !boilerplateSet.has(id)),
    [unassignedIds, boilerplateSet],
  );

  const validationError = splitsValidationError(draftSplits, orderIndex, t);

  const toggleNode = useCallback(
    (volIdx: number, nodeId: number, checked: boolean) =>
      setDraftSplits((prev) =>
        prev.map((split, i) => {
          if (i === volIdx) {
            const nextIds = checked
              ? sortIds([...split.nodeIds, nodeId])
              : split.nodeIds.filter((id) => id !== nodeId);
            return { ...split, nodeIds: nextIds };
          }
          if (checked && split.nodeIds.includes(nodeId)) {
            return { ...split, nodeIds: split.nodeIds.filter((id) => id !== nodeId) };
          }
          return split;
        }),
      ),
    [setDraftSplits, sortIds],
  );
  const patchSplit = useCallback(
    (volIdx: number, patch: SplitPatch) =>
      setDraftSplits((prev) => prev.map((x, i) => (i === volIdx ? { ...x, ...patch } : x))),
    [setDraftSplits],
  );
  const addNodes = useCallback(
    (volIdx: number, ids: number[]) =>
      setDraftSplits((prev) =>
        prev.map((x, i) => (i === volIdx ? { ...x, nodeIds: sortIds([...x.nodeIds, ...ids]) } : x)),
      ),
    [setDraftSplits, sortIds],
  );
  const clearSplit = useCallback(
    (volIdx: number) =>
      setDraftSplits((prev) => prev.map((x, i) => (i === volIdx ? { ...x, nodeIds: [] } : x))),
    [setDraftSplits],
  );
  const removeSplit = useCallback(
    (volIdx: number) => setDraftSplits((prev) => prev.filter((_, i) => i !== volIdx)),
    [setDraftSplits],
  );
  const toggleExpanded = useCallback(
    (key: number) => setExpandedKey((prev) => (prev === key ? null : key)),
    [],
  );

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
      title={t('structure.explicitTitle')}
      size="lg"
      testId="explicit-splits-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.dialogFooterSpread}>
          <QButton
            variant="secondary"
            testId="btn-add-split-volume"
            onClick={() => {
              const key = nextKeyRef.current++;
              setDraftSplits((prev) => [
                ...prev,
                {
                  key,
                  title: structure.title || t('structure.untitledVolume'),
                  subtitle: t('structure.subtitlePatternDefault', { n: prev.length + 1 }),
                  author_line:
                    prev[prev.length - 1]?.author_line ?? structure.authors[0] ?? '',
                  nodeIds: [],
                },
              ]);
              setExpandedKey(key);
            }}
          >
            {t('structure.addVolume')}
          </QButton>
          <div className={styles.formRow} style={{ marginInlineStart: 'auto', gap: 8 }}>
            <QButton variant="secondary" onClick={requestClose}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              disabled={Boolean(validationError)}
              busy={applying}
              testId="confirm-explicit-splits"
              onClick={async () => {
                if (validationError || applying) return;
                const specs: PhysicalSplitSpec[] = draftSplits
                  .map((s) => ({
                    title: s.title.trim() || structure.title || t('structure.untitledVolume'),
                    subtitle: s.subtitle.trim() || undefined,
                    author_line: s.author_line.trim() || undefined,
                    node_ids: sortIds(s.nodeIds),
                  }))
                  .filter((s) => s.node_ids.length > 0);
                if (specs.length === 0) return;
                setApplying(true);
                let ok = false;
                try {
                  ok = await setPhysicalSplits(specs);
                } finally {
                  if (ok) close();
                  else setApplying(false);
                }
              }}
            >
              {t('common.apply')}
            </QButton>
          </div>
        </div>
      )}
    >
      {validationError && (
        <div className={styles.nodePickerAlert} role="alert" data-testid="splits-validation-error">
          <span>{validationError}</span>
        </div>
      )}

      {!validationError && unassignedNonBoilerplate.length > 0 && (
        <div className={styles.assetNote} data-testid="splits-unassigned-note">
          {t('structure.splitsUnassigned', { count: unassignedNonBoilerplate.length })}
        </div>
      )}

      {draftSplits.map((split, idx) => {
        const expanded = split.key === expandedKey;
        return (
          <SplitCard
            key={split.key}
            split={split}
            index={idx}
            expanded={expanded}
            canRemove={draftSplits.length > 1}
            leafEntries={leafEntries}
            orderIndex={orderIndex}
            boilerplateSet={boilerplateSet}
            // Collapsed cards get no membership map, so ticks and keystrokes elsewhere skip them.
            ownerByNode={expanded ? ownerByNode : undefined}
            unassignedIds={expanded ? unassignedIds : undefined}
            onToggleExpanded={toggleExpanded}
            onPatch={patchSplit}
            onToggleNode={toggleNode}
            onAddNodes={addNodes}
            onClear={clearSplit}
            onRemove={removeSplit}
          />
        );
      })}
    </QDialog>
  );
}

interface SplitCardProps {
  split: DraftSplit;
  index: number;
  expanded: boolean;
  canRemove: boolean;
  leafEntries: LeafNodeEntry[];
  orderIndex: Map<number, number>;
  boilerplateSet: Set<number>;
  /** Only the expanded card receives these. */
  ownerByNode?: Map<number, number>;
  unassignedIds?: number[];
  onToggleExpanded: (key: number) => void;
  onPatch: (volIdx: number, patch: SplitPatch) => void;
  onToggleNode: (volIdx: number, nodeId: number, checked: boolean) => void;
  onAddNodes: (volIdx: number, ids: number[]) => void;
  onClear: (volIdx: number) => void;
  onRemove: (volIdx: number) => void;
}

/** One physical book: a summary row when collapsed, its fields and chapter picker when open. */
const SplitCard = memo(function SplitCard({
  split,
  index,
  expanded,
  canRemove,
  leafEntries,
  orderIndex,
  boilerplateSet,
  ownerByNode,
  unassignedIds,
  onToggleExpanded,
  onPatch,
  onToggleNode,
  onAddNodes,
  onClear,
  onRemove,
}: SplitCardProps) {
  const { t, formatNumber } = useI18n();
  const n = index + 1;
  const positions = split.nodeIds
    .map((id) => orderIndex.get(id))
    .filter((p): p is number => p !== undefined);
  const firstPos = positions.length > 0 ? Math.min(...positions) : -1;
  const lastPos = positions.length > 0 ? Math.max(...positions) : -1;
  const wordSum = positions.reduce((sum, p) => sum + leafEntries[p].node.word_count, 0);
  const displayChapterCount = positions.filter((p) => leafEntries[p].node.kind === 'chapter').length;
  const firstTitle = firstPos >= 0 ? leafEntries[firstPos].node.title : '';
  const lastTitle = lastPos >= 0 ? leafEntries[lastPos].node.title : '';
  const range =
    firstPos < 0
      ? t('structure.splitNoChapters')
      : firstPos === lastPos
        ? firstTitle
        : t('structure.splitRange', { first: firstTitle, last: lastTitle });
  const panelId = `split-card-panel-${split.key}`;

  const coarsePointer = useMediaQuery('(pointer: coarse)');
  return (
    <div className={styles.blockCard} data-testid={`split-card-${index}`}>
      <div className={styles.blockCardHeader}>
        <button
          type="button"
          className={styles.splitCardToggle}
          aria-expanded={expanded}
          aria-controls={expanded ? panelId : undefined}
          data-testid={`split-card-toggle-${index}`}
          onClick={() => onToggleExpanded(split.key)}
        >
          <ChevronRight size={13} aria-hidden="true" />
          <strong>{t('structure.splitCardTitle', { n })}</strong>
          {!expanded && (
            <span className={styles.splitCardSummary}>
              <span className="q-sr-only"> · </span>
              <span className={styles.splitCardSummaryTitle}>{split.title}</span>
              <span className={styles.splitCardSummaryRange}>{range}</span>
            </span>
          )}
        </button>
        <div className={styles.ribbonRow}>
          <QBadge tone={split.nodeIds.length > 0 ? 'accent' : 'warn'}>
            {t('structure.splitCardStats', {
              chapters: displayChapterCount,
              words: formatNumber(wordSum),
            })}
          </QBadge>
          {canRemove && (
            <QButton
              variant="ghost"
              size="xs"
              icon={<Trash2 size={12} />}
              ariaLabel={t('structure.splitRemoveAria', { n })}
              testId={`split-remove-${index}`}
              onClick={() => onRemove(index)}
            >
              {t('common.remove')}
            </QButton>
          )}
        </div>
      </div>

      {expanded && (
        <div id={panelId} className={styles.splitCardBody}>
          <div className={styles.formGrid3}>
            <QInput
              label={t('structure.volumeTitle')}
              value={split.title}
              testId={`split-title-${index}`}
              onChange={(v) => onPatch(index, { title: v })}
            />
            <QInput
              label={t('structure.volumeSubtitle')}
              value={split.subtitle}
              placeholder={t('structure.splitSubtitlePlaceholder')}
              testId={`split-subtitle-${index}`}
              onChange={(v) => onPatch(index, { subtitle: v })}
            />
            <QInput
              label={t('structure.volumeAuthor')}
              value={split.author_line}
              placeholder={t('structure.splitAuthorPlaceholder')}
              testId={`split-author-${index}`}
              onChange={(v) => onPatch(index, { author_line: v })}
            />
          </div>

          <div className={styles.nodePicker}>
            <div className={styles.nodePickerHead}>
              <span className={styles.optLabel}>{t('structure.volumeNodes')}</span>
              <div className={styles.ribbonRow}>
                {unassignedIds && unassignedIds.length > 0 && (
                  <QButton
                    variant="ghost"
                    size="xs"
                    testId={`split-take-unassigned-${index}`}
                    onClick={() => onAddNodes(index, unassignedIds)}
                  >
                    {t('structure.splitTakeUnassigned')}
                  </QButton>
                )}
                {split.nodeIds.length > 0 && (
                  <QButton
                    variant="ghost"
                    size="xs"
                    testId={`split-clear-${index}`}
                    onClick={() => onClear(index)}
                  >
                    {t('structure.splitClear')}
                  </QButton>
                )}
              </div>
            </div>

            <QWindowedList
              items={leafEntries}
              rowHeight={coarsePointer ? COARSE_PICKER_ROW_HEIGHT : PICKER_ROW_HEIGHT}
              initialIndex={Math.max(0, firstPos)}
              className={styles.nodePickerList}
              testId={`split-picker-${index}`}
              itemKey={(e) => e.node.id}
              renderItem={({ node, ancestors }) => (
                <SplitNodeRow
                  node={node}
                  ancestors={ancestors}
                  volIdx={index}
                  owner={ownerByNode?.get(node.id)}
                  boilerplate={boilerplateSet.has(node.id)}
                  onToggle={onToggleNode}
                />
              )}
            />
          </div>
        </div>
      )}
    </div>
  );
});

interface SplitNodeRowProps {
  node: LeafNodeEntry['node'];
  ancestors: string[];
  volIdx: number;
  /** Index of the book that holds this chapter, if any. */
  owner: number | undefined;
  boilerplate: boolean;
  onToggle: (volIdx: number, nodeId: number, checked: boolean) => void;
}

const SplitNodeRow = memo(function SplitNodeRow({
  node,
  ancestors,
  volIdx,
  owner,
  boilerplate,
  onToggle,
}: SplitNodeRowProps) {
  const { t, formatNumber } = useI18n();
  const isMine = owner === volIdx;
  const inOther = owner !== undefined && owner !== volIdx;
  return (
    <div
      className={`${styles.nodePickerRow} ${styles.nodePickerRowFixed} ${isMine ? styles.nodePickerRowActive : ''}`}
    >
      <div className={styles.nodePickerMain}>
        <QCheckbox
          label={node.title}
          checked={isMine}
          testId={`split-node-${volIdx}-${node.id}`}
          onChange={(checked) => onToggle(volIdx, node.id, checked)}
        />
        {ancestors.length > 0 && (
          <span className={styles.nodePickerCrumb} data-q-tip={ancestors.join(' › ')}>
            {ancestors[ancestors.length - 1]}
          </span>
        )}
      </div>
      <div className={styles.nodePickerMeta}>
        {boilerplate && <QBadge tone="warn">{t('pane.boilerplateTag')}</QBadge>}
        {inOther && (
          <QBadge tone="neutral">{t('structure.splitCardTitle', { n: owner + 1 })}</QBadge>
        )}
        <span>{t('structure.wordsShort', { words: formatNumber(node.word_count) })}</span>
      </div>
    </div>
  );
});
