import { Trash2 } from '@/ui/icons';
import { useMemo, useRef, useState } from 'react';
import type { PhysicalSplitSpec, StructureReport } from '@/client/types';
import { collectLeafNodes } from '@/state/structureTree';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QCheckbox, QDialog, QInput, QNumberInput } from '@/ui';
import styles from '@/components/studio.module.css';

const DEFAULT_TARGET_PAGES = 260;

/**
 * Physical split dialogs, opened from the Structure ribbon or from canvas guidance
 * (oversize volumes). Mounted once at the Studio root and driven by `studioStore`.
 */
export function SplitDialogs() {
  const { structure, autoSplitRequest, explicitSplitsOpen } = useStudio();
  if (!structure) return null;
  return (
    <>
      {autoSplitRequest && (
        <AutoSplitDialog structure={structure} suggestedPages={autoSplitRequest.targetPages} />
      )}
      {explicitSplitsOpen && <ExplicitSplitsDialog structure={structure} />}
    </>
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
  const { autoSplitVolumes, closeAutoSplit } = useStudio();
  const [targetPages, setTargetPages] = useState(
    Math.min(1200, Math.max(24, Math.round(suggestedPages ?? DEFAULT_TARGET_PAGES))),
  );
  const [titlePrefix, setTitlePrefix] = useState(structure.title);
  const [subtitlePattern, setSubtitlePattern] = useState('Book {n}');
  const [respectContainers, setRespectContainers] = useState(false);
  const [groupLiteraryBooks, setGroupLiteraryBooks] = useState(false);

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) closeAutoSplit();
      }}
      title={t('structure.autoSplitTitle')}
      description={t('structure.autoSplitHint')}
      testId="auto-split-dialog"
      footer={
        <>
          <QButton variant="secondary" onClick={closeAutoSplit}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            testId="confirm-auto-split"
            onClick={async () => {
              closeAutoSplit();
              await autoSplitVolumes({
                targetPages,
                titlePrefix: titlePrefix.trim() || undefined,
                subtitlePattern: subtitlePattern.trim() || undefined,
                respectContainers,
                groupLiteraryBooks,
              });
            }}
          >
            {t('common.apply')}
          </QButton>
        </>
      }
    >
      <div className={styles.formGrid}>
        <QNumberInput
          label={t('structure.targetPages')}
          value={targetPages}
          min={24}
          max={1200}
          step={16}
          unit="pp"
          testId="auto-split-target-pages"
          onChange={setTargetPages}
        />
        <QInput
          label={t('structure.subtitlePattern')}
          value={subtitlePattern}
          placeholder="Book {n}"
          testId="auto-split-subtitle-pattern"
          onChange={setSubtitlePattern}
        />
      </div>
      <QInput
        label={t('structure.titlePrefix')}
        value={titlePrefix}
        testId="auto-split-title-prefix"
        onChange={setTitlePrefix}
      />
      <QCheckbox
        label={t('structure.respectContainers')}
        checked={respectContainers}
        testId="auto-split-respect-containers"
        onChange={setRespectContainers}
      />
      <QCheckbox
        label={t('structure.groupLiteraryBooks')}
        checked={groupLiteraryBooks}
        testId="auto-split-group-books"
        onChange={setGroupLiteraryBooks}
      />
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

function ExplicitSplitsDialog({ structure }: { structure: StructureReport }) {
  const { t, formatNumber } = useI18n();
  const { setPhysicalSplits, setExplicitSplitsOpen } = useStudio();
  const nextKeyRef = useRef(structure.volumes.length + 1);
  const [draftSplits, setDraftSplits] = useState<DraftSplit[]>(() =>
    draftsFromStructure(structure),
  );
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
  const wordsById = useMemo(
    () => new Map(leafEntries.map((e) => [e.node.id, e.node.word_count])),
    [leafEntries],
  );

  const sortIds = (ids: number[]) =>
    Array.from(new Set(ids)).sort(
      (a, b) => (orderIndex.get(a) ?? 0) - (orderIndex.get(b) ?? 0),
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

  const validationError = useMemo(() => {
    if (draftSplits.length === 0) return 'At least one physical book is required.';
    for (let i = 0; i < draftSplits.length; i++) {
      if (draftSplits[i].nodeIds.length === 0) {
        return `Book #${i + 1} has no chapters selected — pick chapters or remove the empty book.`;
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
        return `Book #${i + 1} starts before Book #${prevVolNum} ends — keep physical volumes in reading order.`;
      }
      prevMax = maxP;
      prevVolNum = i + 1;
    }
    return null;
  }, [draftSplits, orderIndex]);

  const toggleNodeInVolume = (volIdx: number, nodeId: number, checked: boolean) => {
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
    );
  };

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
      title={t('structure.explicitTitle')}
      size="lg"
      testId="explicit-splits-dialog"
      footer={
        <>
          <QButton
            variant="secondary"
            testId="btn-add-split-volume"
            onClick={() => {
              const key = nextKeyRef.current++;
              setDraftSplits((prev) => [
                ...prev,
                {
                  key,
                  title: structure.title || 'Untitled',
                  subtitle: `Book ${prev.length + 1}`,
                  author_line:
                    prev[prev.length - 1]?.author_line ?? structure.authors[0] ?? '',
                  nodeIds: [],
                },
              ]);
            }}
          >
            {t('structure.addVolume')}
          </QButton>
          <QButton variant="secondary" onClick={close}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            disabled={Boolean(validationError)}
            testId="confirm-explicit-splits"
            onClick={async () => {
              if (validationError) return;
              const specs: PhysicalSplitSpec[] = draftSplits
                .map((s) => ({
                  title: s.title.trim() || structure.title || 'Untitled',
                  subtitle: s.subtitle.trim() || undefined,
                  author_line: s.author_line.trim() || undefined,
                  node_ids: sortIds(s.nodeIds),
                }))
                .filter((s) => s.node_ids.length > 0);
              if (specs.length > 0) {
                close();
                await setPhysicalSplits(specs);
              }
            }}
          >
            {t('common.apply')}
          </QButton>
        </>
      }
    >
      {validationError && (
        <div className={styles.nodePickerAlert} role="alert" data-testid="splits-validation-error">
          <span>{validationError}</span>
        </div>
      )}

      {!validationError && unassignedNonBoilerplate.length > 0 && (
        <div className={styles.assetNote} data-testid="splits-unassigned-note">
          {unassignedNonBoilerplate.length} chapter(s) are not assigned to any physical book and
          will be omitted from print.
        </div>
      )}

      {draftSplits.map((split, idx) => {
        const wordSum = split.nodeIds.reduce((sum, id) => sum + (wordsById.get(id) ?? 0), 0);
        return (
          <div key={split.key} className={styles.blockCard} data-testid={`split-card-${idx}`}>
            <div className={styles.blockCardHeader}>
              <div className={styles.ribbonRow}>
                <strong>Book #{idx + 1}</strong>
                <QBadge tone={split.nodeIds.length > 0 ? 'accent' : 'warn'}>
                  {split.nodeIds.length} ch · {formatNumber(wordSum)} words
                </QBadge>
              </div>
              {draftSplits.length > 1 && (
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<Trash2 size={12} />}
                  ariaLabel={`Remove Book #${idx + 1}`}
                  testId={`split-remove-${idx}`}
                  onClick={() =>
                    setDraftSplits((prev) => prev.filter((_, i) => i !== idx))
                  }
                >
                  {t('common.remove')}
                </QButton>
              )}
            </div>

            <div className={styles.formGrid3}>
              <QInput
                label={t('structure.volumeTitle')}
                value={split.title}
                testId={`split-title-${idx}`}
                onChange={(v) =>
                  setDraftSplits((prev) => prev.map((x, i) => (i === idx ? { ...x, title: v } : x)))
                }
              />
              <QInput
                label={t('structure.volumeSubtitle')}
                value={split.subtitle}
                placeholder="e.g. Book 1"
                testId={`split-subtitle-${idx}`}
                onChange={(v) =>
                  setDraftSplits((prev) =>
                    prev.map((x, i) => (i === idx ? { ...x, subtitle: v } : x)),
                  )
                }
              />
              <QInput
                label={t('structure.volumeAuthor')}
                value={split.author_line}
                placeholder="Author name"
                testId={`split-author-${idx}`}
                onChange={(v) =>
                  setDraftSplits((prev) =>
                    prev.map((x, i) => (i === idx ? { ...x, author_line: v } : x)),
                  )
                }
              />
            </div>

            <div className={styles.nodePicker}>
              <div className={styles.nodePickerHead}>
                <span className={styles.optLabel}>{t('structure.volumeNodes')}</span>
                <div className={styles.ribbonRow}>
                  {unassignedIds.length > 0 && (
                    <QButton
                      variant="ghost"
                      size="xs"
                      testId={`split-take-unassigned-${idx}`}
                      onClick={() =>
                        setDraftSplits((prev) =>
                          prev.map((x, i) =>
                            i === idx
                              ? { ...x, nodeIds: sortIds([...x.nodeIds, ...unassignedIds]) }
                              : x,
                          ),
                        )
                      }
                    >
                      Take unassigned ({unassignedIds.length})
                    </QButton>
                  )}
                  {split.nodeIds.length > 0 && (
                    <QButton
                      variant="ghost"
                      size="xs"
                      testId={`split-clear-${idx}`}
                      onClick={() =>
                        setDraftSplits((prev) =>
                          prev.map((x, i) => (i === idx ? { ...x, nodeIds: [] } : x)),
                        )
                      }
                    >
                      Clear
                    </QButton>
                  )}
                </div>
              </div>

              <div className={styles.nodePickerList} data-testid={`split-picker-${idx}`}>
                {leafEntries.map(({ node, ancestors }) => {
                  const assignedVol = ownerByNode.get(node.id);
                  const isMine = assignedVol === idx;
                  const inOther = assignedVol !== undefined && assignedVol !== idx;
                  const isBoilerplate = boilerplateSet.has(node.id);
                  return (
                    <div
                      key={node.id}
                      className={`${styles.nodePickerRow} ${isMine ? styles.nodePickerRowActive : ''}`}
                    >
                      <div className={styles.nodePickerMain}>
                        <QCheckbox
                          label={node.title}
                          checked={isMine}
                          testId={`split-node-${idx}-${node.id}`}
                          onChange={(checked) => toggleNodeInVolume(idx, node.id, checked)}
                        />
                        {ancestors.length > 0 && (
                          <span className={styles.nodePickerCrumb} title={ancestors.join(' › ')}>
                            {ancestors[ancestors.length - 1]}
                          </span>
                        )}
                      </div>
                      <div className={styles.nodePickerMeta}>
                        {isBoilerplate && <QBadge tone="warn">Boilerplate</QBadge>}
                        {inOther && (
                          <QBadge tone="neutral">Book #{assignedVol + 1}</QBadge>
                        )}
                        <span>{formatNumber(node.word_count)} w</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          </div>
        );
      })}
    </QDialog>
  );
}
