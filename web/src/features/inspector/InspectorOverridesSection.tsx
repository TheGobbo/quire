import { useEffect, useMemo, useRef, useState } from 'react';
import type { ChapterOverride, ChapterOverrideBounds } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QNumberInput, QSelect } from '@/ui';
import { Eraser, SlidersHorizontal, Trash2 } from '@/ui/icons';
import { CappedSectionList, formatSignedDelta, InspectorRow } from './InspectorRow';
import type { overrideScope } from './overrideScope';
import styles from './Inspector.module.css';

export interface InspectorOverridesSectionProps {
  bounds: ChapterOverrideBounds;
  chapterTitleById: ReadonlyMap<number, string>;
  openingLetterById: ReadonlyMap<number, string>;
  scope: ReturnType<typeof overrideScope>;
  held: boolean;
  holdTip: string;
  onTuneChapter: (nodeId: number) => void;
  resetKey: string;
}

/**
 * Craft Inspector "Chapter Overrides" section (`Inspector` spec 2.10):
 * - Follows left-pane `selectedNodeId` (no duplicate picker).
 * - Fixed-height editor block + 32px note slot so the list below never jumps.
 * - Reads leading & tracking bounds from core `ContractBounds` and opening letter from core.
 */
export function InspectorOverridesSection({
  bounds,
  chapterTitleById,
  openingLetterById,
  scope,
  held,
  holdTip,
  onTuneChapter,
  resetKey,
}: InspectorOverridesSectionProps) {
  const { t, formatNumber } = useI18n();
  const {
    selectedNodeId,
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

  const { owner, entries: overrideEntries, multipleBooks } = scope;
  const bookName = (id: number) => t('pane.volBadge', { id });
  const book = bookName(activeVolumeId);
  const titleCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const title of chapterTitleById.values()) counts.set(title, (counts.get(title) ?? 0) + 1);
    return counts;
  }, [chapterTitleById]);
  const titleOf = (id: number) => {
    const title = chapterTitleById.get(id);
    const position = owner.get(id)?.position;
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
  const activeForm = seedMatch
    ? {
        leading: seedMatch.leadingDeltaPt,
        tracking: seedMatch.trackingEm,
        dropCapAsset: savedOverride?.drop_cap_asset ?? '__default__',
      }
    : savedDraft ?? {
        leading: savedOverride?.leading_delta_pt ?? 0,
        tracking: savedOverride?.tracking_em ?? 0,
        dropCapAsset: savedOverride?.drop_cap_asset ?? '__default__',
      };
  const { leading, tracking, dropCapAsset } = activeForm;
  const updateDraft = (patch: Partial<typeof activeForm>) => {
    if (activeNodeId === null) return;
    setInspectorOverrideDraft(activeNodeId, { ...activeForm, ...patch });
  };
  const setLeading = (v: number) => updateDraft({ leading: v });
  const setTracking = (v: number) => updateDraft({ tracking: v });
  const setDropCapAsset = (v: string) => updateDraft({ dropCapAsset: v });

  const [busyAction, setBusyAction] = useState<'apply' | 'reset' | 'clear' | number | null>(null);
  const leadingWrapRef = useRef<HTMLDivElement | null>(null);

  // Commit the seeded Tune values into the per-chapter draft store, focus Leading, and clear the transient seed.
  useEffect(() => {
    if (!seedMatch || activeNodeId === null) return;
    const seededDropCap = savedOverride?.drop_cap_asset ?? '__default__';
    const frame = window.requestAnimationFrame(() => {
      setInspectorOverrideDraft(activeNodeId, {
        leading: seedMatch.leadingDeltaPt,
        tracking: seedMatch.trackingEm,
        dropCapAsset: seededDropCap,
      });
      leadingWrapRef.current?.querySelector<HTMLInputElement>('input')?.focus();
      seedInspectorOverride(null);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [
    seedMatch,
    activeNodeId,
    savedOverride?.drop_cap_asset,
    setInspectorOverrideDraft,
    seedInspectorOverride,
  ]);

  const openingLetter = activeNodeId === null ? null : openingLetterById.get(activeNodeId);
  const selectedAssetId = dropCapAsset === '__default__' ? null : dropCapAsset;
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

  const leadingRangeTip = t('inspector.overrideRangeHint', {
    min: formatNumber(bounds.leading_delta_pt.min, 2),
    max: formatNumber(bounds.leading_delta_pt.max, 2),
    unit: t('unit.pt'),
  });
  const trackingRangeTip = t('inspector.overrideRangeHint', {
    min: formatNumber(bounds.tracking_em.min, 3),
    max: formatNumber(bounds.tracking_em.max, 3),
    unit: t('unit.em'),
  });

  const handleApply = async () => {
    if (activeNodeId === null) return;
    const nodeId = activeNodeId;
    setBusyAction('apply');
    try {
      const isDefault =
        Math.abs(leading) < 1e-6 && Math.abs(tracking) < 1e-6 && selectedAssetId === null;
      const ok = await updateTypography(
        {
          chapter_overrides: {
            [String(nodeId)]: isDefault
              ? null
              : {
                  leading_delta_pt: leading,
                  tracking_em: tracking,
                  drop_cap_asset: selectedAssetId,
                },
          },
        },
        true,
        { recompileIfCompiled: true },
      );
      if (ok) setInspectorOverrideDraft(nodeId, null);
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
      if (ok) setInspectorOverrideDraft(nodeId, null);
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
      if (ok) clearInspectorOverrideDrafts();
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
                title={leadingRangeTip}
                value={leading}
                min={bounds.leading_delta_pt.min}
                max={bounds.leading_delta_pt.max}
                step={0.05}
                unit={t('unit.pt')}
                disabled={fieldsDisabled}
                testId="override-leading-input"
                onChange={setLeading}
              />
            </div>
            <QNumberInput
              label={t('inspector.overrideTracking')}
              title={trackingRangeTip}
              value={tracking}
              min={bounds.tracking_em.min}
              max={bounds.tracking_em.max}
              step={0.005}
              precision={4}
              unit={t('unit.em')}
              disabled={fieldsDisabled}
              testId="override-tracking-input"
              onChange={setTracking}
            />
          </div>

          <QSelect
            label={t('inspector.overrideDropCap')}
            title={
              openingLetter
                ? t('inspector.overrideStartsWith', { letter: openingLetter })
                : undefined
            }
            value={dropCapAsset}
            disabled={fieldsDisabled}
            userText
            testId="override-dropcap-select"
            options={dropCapOptions}
            onChange={setDropCapAsset}
          />

          <div className={styles.overrideNoteSlot}>
            {hasLetterMismatch && selectedAssetId && openingLetter && (
              <span
                className={styles.overrideMismatch}
                role="note"
                data-testid="override-letter-mismatch"
              >
                {t('inspector.overrideLetterMismatch', {
                  chapterLetter: openingLetter,
                  assetId: selectedAssetId,
                })}
              </span>
            )}
          </div>

          <div className={styles.overrideFooter}>
            <QButton
              variant="ghost"
              size="xs"
              icon={<Eraser size={12} />}
              busy={busyAction === 'reset'}
              held={busyAction !== 'reset' && (isBusy || held)}
              title={isBusy || held ? holdTip : undefined}
              className={!savedOverride ? styles.overrideResetHidden : undefined}
              testId="override-reset-btn"
              onClick={() => void handleResetOne(activeNodeId)}
            >
              {t('common.reset')}
            </QButton>
            <QButton
              variant="primary"
              size="xs"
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
        activeIndex={activeListIndex}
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
              outcomeSlot={status && <QBadge tone="neutral">{status}</QBadge>}
              testId={`override-row-${nodeId}`}
              meta={<span>{parts.join(' · ')}</span>}
              actions={
                <>
                  <QButton
                    variant={foreign ? 'secondary' : 'ghost'}
                    size="xs"
                    icon={foreign ? undefined : <SlidersHorizontal size={13} />}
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

      {overrideEntries.length > 0 && (
        <div className={styles.clearAllRow}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Eraser size={12} />}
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
