import { useEffect, useMemo, useRef, useState } from 'react';
import type { ChapterOverride, ChapterOverrideBounds, ChapterOverridePatch } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { collectLeafIds } from '@/state/structureTree';
import { QBadge, QButton, QNumberInput, QPendingSpinner, QSelect } from '@/ui';
import { Eraser, SlidersHorizontal, Trash2 } from '@/ui/icons';
import { CappedSectionList, formatSignedDelta, InspectorBrief, InspectorRow } from './InspectorRow';
import type { overrideScope } from './overrideScope';
import styles from './Inspector.module.css';

export interface InspectorOverridesSectionProps {
  bounds: ChapterOverrideBounds;
  chapterTitleById: ReadonlyMap<number, string>;
  openingLetterById: ReadonlyMap<number, string>;
  scope: ReturnType<typeof overrideScope>;
  changedChapters?: readonly number[];
  held: boolean;
  holdTip: string;
  onTuneChapter: (nodeId: number) => void;
  resetKey: string;
}

/**
 * Craft Inspector "Chapter Overrides" section (`Inspector` spec 2.10):
 * - Follows left-pane `selectedNodeId` (no duplicate picker).
 * - The editor keeps its height, and a note shares the row with Apply, so the list below never jumps.
 * - Reads leading & tracking bounds from core `ContractBounds` and opening letter from core.
 */
export function InspectorOverridesSection({
  bounds,
  chapterTitleById,
  openingLetterById,
  scope,
  changedChapters,
  held,
  holdTip,
  onTuneChapter,
  resetKey,
}: InspectorOverridesSectionProps) {
  const { t, formatNumber } = useI18n();
  const {
    selectedNodeId,
    structure,
    loadAllTreeNodes,
    activeVolumeId,
    volumeSettings,
    localAssets,
    inspectorSeedOverride,
    inspectorOverrideDrafts,
    seedInspectorOverride,
    setInspectorOverrideDraft,
    clearInspectorOverrideDrafts,
    updateTypography,
  } = useStudioShallow((s) => ({
    selectedNodeId: s.selectedNodeId,
    structure: s.structure,
    loadAllTreeNodes: s.loadAllTreeNodes,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    localAssets: s.localAssets,
    inspectorSeedOverride: s.inspectorSeedOverride,
    inspectorOverrideDrafts: s.inspectorOverrideDrafts,
    seedInspectorOverride: s.seedInspectorOverride,
    setInspectorOverrideDraft: s.setInspectorOverrideDraft,
    clearInspectorOverrideDrafts: s.clearInspectorOverrideDrafts,
    updateTypography: s.updateTypography,
  }));

  const { owner, entries, multipleBooks } = scope;
  // Excluded chapters have no printed position. Resolve them in manuscript order
  // only when an open section has retained settings outside the outline window.
  const hasExcluded = entries.some((entry) => entry.printedBy === undefined);
  const [failedOutline, setFailedOutline] = useState<string | null>(null);
  const loading = hasExcluded && structure?.tree_truncated && failedOutline !== resetKey;
  useEffect(() => {
    if (!loading) return;
    let current = true;
    void loadAllTreeNodes().then((report) => {
      if (current && (!report || report.tree_truncated)) setFailedOutline(resetKey);
    });
    return () => { current = false; };
  }, [loading, loadAllTreeNodes, resetKey]);
  const sourcePositions = useMemo(() => {
    if (!hasExcluded || !structure || structure.tree_truncated) return null;
    return new Map(collectLeafIds(structure.tree).map((id, index) => [id, index + 1]));
  }, [hasExcluded, structure]);
  const overrideEntries = hasExcluded
    ? entries.filter(({ nodeId, printedBy }) => printedBy !== undefined || sourcePositions?.has(nodeId))
    : entries;

  const bookName = (id: number) => t('pane.volBadge', { id });
  const book = bookName(activeVolumeId);
  const titleCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const title of chapterTitleById.values()) counts.set(title, (counts.get(title) ?? 0) + 1);
    return counts;
  }, [chapterTitleById]);
  const titleOf = (id: number) => {
    const title = chapterTitleById.get(id);
    const position = owner.get(id)?.position ?? sourcePositions?.get(id);
    if (!position) return title || t('pane.excludedTag');
    if (!title) return t('inspector.overrideFallbackTitle', { id: position });
    return titleCounts.get(title) === 1 ? title : `${formatNumber(position, 0)} · ${title}`;
  };
  const selectedOwner = selectedNodeId === null ? undefined : owner.get(selectedNodeId)?.book;
  const initials = useMemo(() => localAssets?.initials ?? [], [localAssets?.initials]);

  const activeNodeId =
    selectedNodeId !== null &&
    (selectedOwner === activeVolumeId || (selectedOwner === undefined && chapterTitleById.has(selectedNodeId)))
      ? selectedNodeId
      : null;

  const savedOverride: ChapterOverride | undefined =
    activeNodeId !== null ? volumeSettings?.layout.chapter_overrides?.[String(activeNodeId)] : undefined;

  const seedMatch =
    inspectorSeedOverride && activeNodeId === inspectorSeedOverride.nodeId
      ? inspectorSeedOverride
      : null;

  const savedDraft = activeNodeId !== null ? inspectorOverrideDrafts[activeNodeId] : undefined;
  // An untouched field follows the saved chapter through Undo, Redo and automatic nudges.
  const draft: ChapterOverridePatch | undefined = savedDraft || seedMatch
    ? {
        ...savedDraft?.leading_delta_pt,
        ...savedDraft?.tracking_em,
        ...savedDraft?.drop_cap_asset,
        ...(seedMatch && { leading_delta_pt: seedMatch.leadingDeltaPt, tracking_em: seedMatch.trackingEm }),
      }
    : undefined;
  const leading = draft?.leading_delta_pt ?? savedOverride?.leading_delta_pt ?? 0;
  const tracking = draft?.tracking_em ?? savedOverride?.tracking_em ?? 0;
  const selectedAssetId = draft?.drop_cap_asset === undefined
    ? savedOverride?.drop_cap_asset ?? null
    : draft.drop_cap_asset;
  const updateDraft = (patch: ChapterOverridePatch) => {
    if (activeNodeId !== null) setInspectorOverrideDraft(activeNodeId, patch);
  };

  const [busyAction, setBusyAction] = useState<'apply' | 'reset' | 'clear' | number | null>(null);
  const [typing, setTyping] = useState(false);
  const leadingWrapRef = useRef<HTMLDivElement | null>(null);

  // Commit the seeded Tune values into the per-chapter draft store, focus Leading, and clear the transient seed.
  useEffect(() => {
    if (!seedMatch || activeNodeId === null) return;
    const frame = window.requestAnimationFrame(() => {
      setInspectorOverrideDraft(activeNodeId, {
        leading_delta_pt: seedMatch.leadingDeltaPt,
        tracking_em: seedMatch.trackingEm,
      });
      leadingWrapRef.current?.querySelector<HTMLInputElement>('input')?.focus();
      seedInspectorOverride(null);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [
    seedMatch,
    activeNodeId,
    setInspectorOverrideDraft,
    seedInspectorOverride,
  ]);

  const openingLetter = activeNodeId === null ? null : openingLetterById.get(activeNodeId);
  const initialLetters = useMemo(() => {
    const letters = new Map(Object.entries(localAssets?.initial_letters ?? {}));
    if (savedOverride?.drop_cap_asset && savedOverride.drop_cap_letter) {
      letters.set(savedOverride.drop_cap_asset, savedOverride.drop_cap_letter);
    }
    return letters;
  }, [localAssets?.initial_letters, savedOverride]);
  const selectedInitialLetter = selectedAssetId ? initialLetters.get(selectedAssetId) : null;
  const hasLetterMismatch = Boolean(
    openingLetter && selectedInitialLetter && selectedInitialLetter !== openingLetter,
  );

  const isBusy = busyAction !== null;
  const fieldsDisabled = isBusy || held;

  const leadingTip = t('inspector.overrideLeadingTip', {
    min: formatNumber(bounds.leading_delta_pt.min, 2),
    max: formatNumber(bounds.leading_delta_pt.max, 2),
    unit: t('unit.pt'),
  });
  const trackingTip = t('inspector.overrideTrackingTip', {
    min: formatNumber(bounds.tracking_em.min, 3),
    max: formatNumber(bounds.tracking_em.max, 3),
    unit: t('unit.em'),
  });

  const handleApply = async () => {
    if (activeNodeId === null || !draft) return;
    const nodeId = activeNodeId;
    setBusyAction('apply');
    try {
      const ok = await updateTypography(
        { chapter_overrides: { [String(nodeId)]: draft } },
        true,
        { recompileIfCompiled: true },
      );
      if (ok) clearInspectorOverrideDrafts(inspectorOverrideDrafts, nodeId);
    } finally {
      setBusyAction(null);
    }
  };

  const handleResetOne = async (nodeId: number) => {
    setBusyAction(nodeId === activeNodeId ? 'reset' : nodeId);
    try {
      const ok = await updateTypography(
        { chapter_overrides: { [String(nodeId)]: null } },
        true,
        { recompileIfCompiled: true },
      );
      if (ok) clearInspectorOverrideDrafts(inspectorOverrideDrafts, nodeId);
    } finally {
      setBusyAction(null);
    }
  };

  const handleClearAll = async () => {
    setBusyAction('clear');
    try {
      const ok = await updateTypography({ clear_chapter_overrides: true }, true, {
        recompileIfCompiled: true,
      });
      if (ok) clearInspectorOverrideDrafts(inspectorOverrideDrafts);
    } finally {
      setBusyAction(null);
    }
  };

  const dropCapOptions = useMemo(() => {
    const ids = new Set(initials);
    if (selectedAssetId) ids.add(selectedAssetId);
    return [
      { value: '__default__', label: t('inspector.overrideDefault') },
      ...[...ids].map((id) => {
        const letter = initialLetters.get(id);
        const matches = Boolean(openingLetter && letter === openingLetter);
        return {
          value: id,
          label: matches
            ? t('inspector.overrideMatches', { id, letter: openingLetter! })
            : id,
        };
      }),
    ];
  }, [initials, initialLetters, selectedAssetId, openingLetter, t]);

  const changes = useMemo(() => changedChapters && new Set(changedChapters), [changedChapters]);
  const firstChange = changes ? overrideEntries.findIndex(({ nodeId }) => changes.has(nodeId)) : -1;
  const activeListIndex =
    activeNodeId !== null ? overrideEntries.findIndex((e) => e.nodeId === activeNodeId) : -1;

  return (
    <>
      {activeNodeId === null || !volumeSettings ? (
        <div
          className={`${styles.overrideEditor} ${styles.overrideEditorEmpty}`}
          data-testid="override-editor-empty"
        >
          <p className={styles.emptyHint}>{t(volumeSettings ? 'inspector.overridesEmpty' : 'common.loading')}</p>
        </div>
      ) : (
        <div
          className={styles.overrideEditor}
          data-testid={`override-editor-${activeNodeId}`}
        >
          <strong className={styles.overrideChapterTitle}>
            {multipleBooks && `${book} · `}
            {selectedOwner === undefined && `${t('pane.excludedTag')} · `}
            {titleOf(activeNodeId)}
          </strong>

          <div className={styles.fields2}>
            <div ref={leadingWrapRef}>
              <QNumberInput
                label={t('inspector.overrideLeading')}
                title={leadingTip}
                value={leading}
                min={bounds.leading_delta_pt.min}
                max={bounds.leading_delta_pt.max}
                step={0.05}
                unit={t('unit.pt')}
                disabled={fieldsDisabled}
                onPendingChange={setTyping}
                testId="override-leading-input"
                onChange={(leading_delta_pt) => updateDraft({ leading_delta_pt })}
              />
            </div>
            <QNumberInput
              label={t('inspector.overrideTracking')}
              title={trackingTip}
              value={tracking}
              min={bounds.tracking_em.min}
              max={bounds.tracking_em.max}
              step={0.005}
              precision={4}
              unit={t('unit.em')}
              disabled={fieldsDisabled}
              onPendingChange={setTyping}
              testId="override-tracking-input"
              onChange={(tracking_em) => updateDraft({ tracking_em })}
            />
          </div>

          <QSelect
            label={t('inspector.overrideDropCap')}
            title={
              openingLetter
                ? `${t('inspector.overrideDropCapTip')} · ${t('inspector.overrideStartsWith', { letter: openingLetter })}`
                : t('inspector.overrideDropCapTip')
            }
            value={selectedAssetId ?? '__default__'}
            disabled={fieldsDisabled}
            userText
            testId="override-dropcap-select"
            options={dropCapOptions}
            onChange={(id) => updateDraft({ drop_cap_asset: id === '__default__' ? null : id })}
          />

          <div className={styles.overrideFooter}>
            {hasLetterMismatch && selectedAssetId && openingLetter && (
              <span className={styles.overrideMismatch}>
                <InspectorBrief
                  text={t('inspector.overrideStartsWith', { letter: openingLetter })}
                  tip={t('inspector.overrideLetterMismatch', {
                    chapterLetter: openingLetter,
                    assetId: selectedAssetId,
                  })}
                  testId="override-letter-mismatch"
                />
              </span>
            )}
            <QButton
              variant="ghost"
              size="xs"
              icon={<Eraser size={12} />}
              busy={busyAction === 'reset'}
              held={busyAction !== 'reset' && (isBusy || held)}
              title={isBusy || held ? holdTip : t('inspector.removeOverrideAria', { title: titleOf(activeNodeId) })}
              ariaLabel={t('common.reset')}
              className={!savedOverride ? styles.overrideResetHidden : undefined}
              testId="override-reset-btn"
              onClick={() => void handleResetOne(activeNodeId)}
            >
              <span className={styles.overrideResetLabel}>{t('common.reset')}</span>
            </QButton>
            <QButton
              variant="primary"
              size="xs"
              disabled={!draft && !typing}
              busy={busyAction === 'apply'}
              held={busyAction !== 'apply' && (isBusy || held)}
              reserveBusyWidth
              title={isBusy || held ? holdTip : undefined}
              testId="override-apply-btn"
              onClick={() => void handleApply()}
            >
              {t('common.apply')}
            </QButton>
          </div>
        </div>
      )}

      <CappedSectionList
        items={overrideEntries}
        activeIndex={Math.max(activeListIndex, firstChange)}
        resetKey={resetKey}
        showMoreTestId="inspector-overrides-show-more"
        renderRow={({ nodeId, override, printedBy }) => {
          const title = titleOf(nodeId);
          const foreign = printedBy !== undefined && printedBy !== activeVolumeId;
          const status = foreign
            ? t('inspector.overrideInactive')
            : printedBy === undefined && chapterTitleById.has(nodeId) ? t('pane.excludedTag') : undefined;
          const tune = [t('inspector.overrideTune'), title, multipleBooks && bookName(printedBy ?? activeVolumeId)]
            .filter(Boolean).join(' · ');
          const remove = [t('inspector.removeOverrideAria', { title }), multipleBooks && book, status]
            .filter(Boolean).join(' · ');
          const parts: string[] = [];
          if (Math.abs(override.leading_delta_pt) > 1e-6) {
            parts.push(
              t('inspector.overrideLeadingVal', {
                delta: formatSignedDelta(override.leading_delta_pt, 2, formatNumber),
              }),
            );
          }
          if (Math.abs(override.tracking_em) > 1e-6) {
            parts.push(
              t('inspector.overrideTrackingVal', {
                delta: formatSignedDelta(override.tracking_em, 3, formatNumber),
              }),
            );
          }
          if (override.drop_cap_asset) {
            parts.push(t('inspector.overrideInitialVal', { id: override.drop_cap_asset }));
          }

          return (
            <InspectorRow
              key={nodeId}
              title={title}
              current={activeNodeId === nodeId}
              tutorialChange={changes?.has(nodeId)}
              outcomeSlot={status && <QBadge tone="neutral">{status}</QBadge>}
              testId={`override-row-${nodeId}`}
              meta={<span>{parts.join(' · ')}</span>}
              actions={
                <>
                  <QButton
                    variant={foreign ? 'secondary' : 'ghost'}
                    size="xs"
                    icon={foreign ? undefined : <SlidersHorizontal size={13} />}
                    tutorialTarget={`override-tune-${nodeId}`}
                    ariaLabel={tune}
                    title={tune}
                    onClick={() => onTuneChapter(nodeId)}
                  >
                    {foreign && bookName(printedBy)}
                  </QButton>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Trash2 size={13} />}
                    ariaLabel={remove}
                    title={remove}
                    testId={`override-delete-${nodeId}`}
                    busy={busyAction === nodeId}
                    held={busyAction !== nodeId && (isBusy || held)}
                    onClick={() => void handleResetOne(nodeId)}
                  />
                </>
              }
            />
          );
        }}
      />

      {overrideEntries.length < entries.length && (
        loading ? <QPendingSpinner pending variant="inline" label={t('pane.loadingChapters')} /> : (
          <p className={styles.emptyHint} role="status">
            {t('pane.loadChaptersFailed')}{' '}
            {structure?.tree_truncated && (
              <QButton variant="secondary" size="xs" onClick={() => setFailedOutline(null)}>
                {t('pane.retryLoadChapters')}
              </QButton>
            )}
          </p>
        )
      )}
      {entries.length > 0 && (
        <div className={styles.clearAllRow}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Eraser size={12} />}
            disabled={loading}
            busy={busyAction === 'clear'}
            held={busyAction !== 'clear' && (isBusy || held)}
            title={isBusy || held ? holdTip : undefined}
            testId="override-clear-all-btn"
            onClick={() => void handleClearAll()}
          >
            {t('inspector.clearOverrides')}{multipleBooks && ` · ${book}`}
          </QButton>
        </div>
      )}
    </>
  );
}
