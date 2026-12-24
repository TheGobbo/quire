import { useMemo, useRef, useState, type DragEvent } from 'react';
import {
  formatByteSize,
  formatStructuredWarning,
  isInformationalWarning,
} from '@/client/humanizeError';
import type {
  ApplyReplaceManuscriptArgs,
  ChromeAssetAction,
  ChromeAssetPolicy,
  ReplaceImageConflictPolicy,
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
  ReplaceMatchDecision,
  ReplaceMatchReviewRow,
  StructurePolicy,
} from '@/client/types';
import { structurePolicyOptions } from '@/features/panels/inspectorWarnings';
import { useI18n, type I18nContextValue } from '@/i18n';
import { MANUSCRIPT_ACCEPT } from '@/state/store/helpers';
import {
  QBadge,
  QButton,
  QSectionHeading,
  QSegmentedControl,
  QSelect,
  QSwitch,
} from '@/ui';
import { Info, RefreshCw, TriangleAlert, Upload } from '@/ui/icons';
import styles from './ReplaceSource.module.css';

export const DEFAULT_REPLACE_STAGE_OPTIONS: ReplaceManuscriptStageOptions = {
  preserve_nudges: false,
  image_conflict_policy: 'preserve_quire_replaced',
  chrome_asset_policy: 'promote_to_custom',
  structure_policy: 'auto',
};

export function buildApplyReplaceArgs(
  report: Pick<ReplaceManuscriptStageReport, 'stage_id' | 'state_version' | 'source_digest'>,
): ApplyReplaceManuscriptArgs {
  return {
    stage_id: report.stage_id,
    expected_state_version: report.state_version,
    source_digest: report.source_digest,
  };
}

export function localizeReplaceImportWarnings(
  report: Pick<ReplaceManuscriptStageReport, 'structured_import_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): string[] {
  return report.structured_import_warnings.map((w) => formatStructuredWarning(w, i18n));
}

export function splitReplaceImportWarnings(
  report: Pick<ReplaceManuscriptStageReport, 'structured_import_warnings'>,
  i18n: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'>,
): { warnings: string[]; notes: string[] } {
  const warnings: string[] = [];
  const notes: string[] = [];
  for (const w of report.structured_import_warnings) {
    const line = formatStructuredWarning(w, i18n);
    if (isInformationalWarning(w)) notes.push(line);
    else warnings.push(line);
  }
  return { warnings, notes };
}

export function hasStructuralLosses(
  report: Pick<
    ReplaceManuscriptStageReport,
    'lost_containers' | 'lost_user_renames_or_exclusions' | 'added_pages_dropped'
  >,
): boolean {
  return (
    report.lost_containers.length > 0 ||
    report.lost_user_renames_or_exclusions.length > 0 ||
    report.added_pages_dropped.length > 0
  );
}

export interface ReplaceSourceBodyProps {
  selectedFileName: string | null;
  failedFileName?: string | null;
  selectedFileBytes: number | null;
  textDraftCount: number;
  options: ReplaceManuscriptStageOptions;
  onOptionsChange: (next: ReplaceManuscriptStageOptions) => void;
  onSelectFile: (file: File) => void;
  report: ReplaceManuscriptStageReport | null;
  staging: boolean;
  staleRefreshedNotice?: boolean;
  disabled?: boolean;
  onReviewDecision?: (rowId: string, decision: ReplaceMatchDecision) => void;
}

export function ReplaceSourceBody({
  selectedFileName,
  failedFileName,
  selectedFileBytes,
  textDraftCount,
  options,
  onOptionsChange,
  onSelectFile,
  report,
  staging,
  staleRefreshedNotice = false,
  disabled = false,
  onReviewDecision,
}: ReplaceSourceBodyProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [dragOver, setDragOver] = useState(false);

  const imageConflictOptions = useMemo(
    () => [
      {
        value: 'preserve_quire_replaced' satisfies ReplaceImageConflictPolicy,
        label: t('replaceSource.imageConflict.preserve'),
      },
      {
        value: 'overwrite_with_incoming' satisfies ReplaceImageConflictPolicy,
        label: t('replaceSource.imageConflict.overwrite'),
      },
    ],
    [t],
  );

  const chromePolicyOptions = useMemo(
    () => [
      {
        value: 'promote_to_custom' satisfies ChromeAssetPolicy,
        label: t('replaceSource.chromePolicy.promote'),
      },
      {
        value: 'clear_unmatched' satisfies ChromeAssetPolicy,
        label: t('replaceSource.chromePolicy.clear'),
      },
    ],
    [t],
  );

  const policyOptions = useMemo(() => structurePolicyOptions(t), [t]);

  const { warnings: importWarningLines, notes: importNoteLines } = useMemo(
    () => (report ? splitReplaceImportWarnings(report, i18n) : { warnings: [], notes: [] }),
    [report, i18n],
  );

  const decisionOptions = (idx: number) => [
    {
      value: 'drop' as const,
      label: t('replaceSource.reviewDrop'),
      testId: `replace-review-drop-${idx}`,
    },
    {
      value: 'keep' as const,
      label: t('replaceSource.reviewKeep'),
      testId: `replace-review-keep-${idx}`,
    },
  ];

  const reviewKindLabel = (row: ReplaceMatchReviewRow): string =>
    row.kind === 'chapter_override'
      ? t('replaceSource.reviewKind.chapter')
      : t('replaceSource.reviewKind.figure');

  const reviewEvidenceLabel = (row: ReplaceMatchReviewRow): string => {
    switch (row.evidence) {
      case 'positional_only':
        return t('replaceSource.reviewEvidence.positional');
      case 'ambiguous_candidate':
        return t('replaceSource.reviewEvidence.ambiguous');
      case 'title_only':
        return t('replaceSource.reviewEvidence.titleOnly');
    }
  };

  const handleDrop = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    setDragOver(false);
    if (disabled) return;
    const file = e.dataTransfer.files?.[0];
    if (file) onSelectFile(file);
  };

  const handleDragOver = (e: DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (!disabled) setDragOver(true);
  };

  const handleDragLeave = (e: DragEvent<HTMLDivElement>) => {
    e.stopPropagation();
    setDragOver(false);
  };

  const chromeActionMeta = (
    action: ChromeAssetAction,
  ): { label: string; tone: 'ok' | 'accent' | 'warn' } => {
    switch (action) {
      case 'preserved':
        return { label: t('replaceSource.chromeAction.preserved'), tone: 'ok' };
      case 'promoted_to_custom':
        return { label: t('replaceSource.chromeAction.promoted'), tone: 'accent' };
      case 'cleared':
        return { label: t('replaceSource.chromeAction.cleared'), tone: 'warn' };
    }
  };

  return (
    <div className={styles.body} data-testid="replace-source-body">
      <div className={styles.section}>
        <QSectionHeading>{t('replaceSource.fileHeading')}</QSectionHeading>
        <input
          ref={fileInputRef}
          type="file"
          accept={`${MANUSCRIPT_ACCEPT},.zip`}
          disabled={disabled}
          tabIndex={-1}
          aria-label={t('replaceSource.chooseFile')}
          className="q-sr-only"
          data-testid="replace-source-input"
          onChange={(e) => {
            const f = e.target.files?.[0];
            if (f) onSelectFile(f);
            e.target.value = '';
          }}
        />
        <div
          className={dragOver ? `${styles.dropzone} ${styles.dropzoneActive}` : styles.dropzone}
          data-testid="replace-source-dropzone"
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={handleDrop}
        >
          <p className={styles.dropzoneTitle}>
            {selectedFileName
              ? selectedFileBytes !== null
                ? `${selectedFileName} (${formatByteSize(selectedFileBytes, t, formatNumber)})`
                : selectedFileName
              : t('replaceSource.dropzoneTitle')}
          </p>
          <p className={styles.dropzoneSub}>{t('replaceSource.dropzoneHint')}</p>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Upload size={13} />}
            disabled={disabled}
            testId="replace-source-pick"
            onClick={() => fileInputRef.current?.click()}
          >
            {selectedFileName ? t('replaceSource.chooseAnother') : t('replaceSource.chooseFile')}
          </QButton>
        </div>
        {failedFileName && (
          <div className={styles.warnBanner} role="alert">
            <TriangleAlert size={15} className={styles.warnIcon} />
            <span>
              <bdi className={styles.dropzoneTitle}>{failedFileName}</bdi>
              <br />
              {t('errors.fileReadFailed')}
            </span>
          </div>
        )}
      </div>

      <div className={styles.section}>
        <QSectionHeading>{t('replaceSource.optionsHeading')}</QSectionHeading>
        <div className={styles.optionsList}>
          <div className={styles.optionItem}>
            <QSwitch
              label={t('replaceSource.preserveNudges')}
              checked={options.preserve_nudges}
              disabled={disabled}
              testId="replace-opt-preserve-nudges"
              onChange={(preserve_nudges) => onOptionsChange({ ...options, preserve_nudges })}
            />
            <p className={styles.hint}>{t('replaceSource.preserveNudgesHint')}</p>
          </div>
          <div className={styles.policyGrid}>
            <QSelect
              label={t('replaceSource.imageConflictLabel')}
              title={t('replaceSource.imageConflictTip')}
              value={options.image_conflict_policy}
              options={imageConflictOptions}
              disabled={disabled}
              testId="replace-opt-image-conflict"
              onChange={(val) =>
                onOptionsChange({
                  ...options,
                  image_conflict_policy: val as ReplaceImageConflictPolicy,
                })
              }
            />
            <QSelect
              label={t('replaceSource.chromePolicyLabel')}
              title={t('replaceSource.chromePolicyTip')}
              value={options.chrome_asset_policy}
              options={chromePolicyOptions}
              disabled={disabled}
              testId="replace-opt-chrome-policy"
              onChange={(val) =>
                onOptionsChange({
                  ...options,
                  chrome_asset_policy: val as ChromeAssetPolicy,
                })
              }
            />
            <QSelect<StructurePolicy>
              label={t('import.structurePolicyLabel')}
              title={t('import.structurePolicyTip')}
              value={options.structure_policy}
              options={policyOptions}
              disabled={disabled}
              testId="replace-opt-structure-policy"
              onChange={(structure_policy) => onOptionsChange({ ...options, structure_policy })}
            />
          </div>
        </div>
      </div>

      {textDraftCount > 0 && (
        <div className={styles.warnBanner} role="status" data-testid="replace-source-drafts-note">
          <TriangleAlert size={15} className={styles.warnIcon} />
          <span>
            {tp('replaceSource.unsavedDraftsDiscarded', textDraftCount, {
              count: formatNumber(textDraftCount, 0),
            })}
          </span>
        </div>
      )}

      {staleRefreshedNotice && (
        <div
          className={styles.infoBanner}
          role="status"
          data-testid="replace-source-stale-notice"
        >
          <RefreshCw size={15} className={styles.infoIcon} />
          <span>{t('replaceSource.stalePreviewRefreshed')}</span>
        </div>
      )}

      {report && (
        <div
          className={
            staging ? `${styles.previewCard} ${styles.previewStaging}` : styles.previewCard
          }
          aria-busy={staging ? true : undefined}
          data-testid="replace-source-preview"
        >
          <div className={styles.previewHeader} data-testid="replace-preview-chapters">
            <span className={styles.chapterHeadline}>
              {t('replaceSource.chaptersTransition', {
                before: formatNumber(report.before_chapters, 0),
                after: formatNumber(report.after_chapters, 0),
              })}
            </span>
            <QBadge
              tone={report.splits_status === 'preserved' ? 'ok' : 'warn'}
              testId="replace-preview-splits"
            >
              {report.splits_status === 'preserved'
                ? t('replaceSource.splitsPreserved')
                : t('replaceSource.splitsReset')}
            </QBadge>
          </div>

          <div className={styles.badgeRow} data-testid="replace-preview-stats">
            <QBadge tone={report.matched_chapters > 0 ? 'ok' : 'warn'}>
              {tp('replaceSource.matchedChapters', report.matched_chapters, {
                count: formatNumber(report.matched_chapters, 0),
              })}
            </QBadge>
            {report.matched_by_position_fallback > 0 && (
              <QBadge tone="accent" testId="replace-preview-positional">
                {tp('replaceSource.positionalFallback', report.matched_by_position_fallback, {
                  count: formatNumber(report.matched_by_position_fallback, 0),
                })}
              </QBadge>
            )}
            {report.chapter_overrides_migrated > 0 && (
              <QBadge tone="neutral">
                {tp('replaceSource.overridesMigrated', report.chapter_overrides_migrated, {
                  count: formatNumber(report.chapter_overrides_migrated, 0),
                })}
              </QBadge>
            )}
            {report.chapter_overrides_dropped > 0 && (
              <QBadge tone="warn">
                {tp('replaceSource.overridesDropped', report.chapter_overrides_dropped, {
                  count: formatNumber(report.chapter_overrides_dropped, 0),
                })}
              </QBadge>
            )}
            {report.images_preserved_overrides > 0 && (
              <QBadge tone="neutral">
                {tp('replaceSource.imageOverridesPreserved', report.images_preserved_overrides, {
                  count: formatNumber(report.images_preserved_overrides, 0),
                })}
              </QBadge>
            )}
            {report.images_dropped_overrides > 0 && (
              <QBadge tone="warn">
                {tp('replaceSource.imageOverridesDropped', report.images_dropped_overrides, {
                  count: formatNumber(report.images_dropped_overrides, 0),
                })}
              </QBadge>
            )}
            {report.divider_overrides_migrated > 0 && (
              <QBadge tone="neutral">
                {tp('replaceSource.dividersMigrated', report.divider_overrides_migrated, {
                  count: formatNumber(report.divider_overrides_migrated, 0),
                })}
              </QBadge>
            )}
            {report.divider_overrides_dropped > 0 && (
              <QBadge tone="warn">
                {tp('replaceSource.dividersDropped', report.divider_overrides_dropped, {
                  count: formatNumber(report.divider_overrides_dropped, 0),
                })}
              </QBadge>
            )}
            {report.added_pages_preserved > 0 && (
              <QBadge tone="neutral">
                {tp('replaceSource.addedPagesPreserved', report.added_pages_preserved, {
                  count: formatNumber(report.added_pages_preserved, 0),
                })}
              </QBadge>
            )}
            {report.excluded_chapters_kept > 0 && (
              <QBadge tone="neutral" testId="replace-preview-excluded-kept">
                {tp('replaceSource.excludedChaptersKept', report.excluded_chapters_kept, {
                  count: formatNumber(report.excluded_chapters_kept, 0),
                })}
              </QBadge>
            )}
            {report.keep_with_next_cleared > 0 && (
              <QBadge tone="neutral">
                {tp('replaceSource.keepWithNextCleared', report.keep_with_next_cleared, {
                  count: formatNumber(report.keep_with_next_cleared, 0),
                })}
              </QBadge>
            )}
          </div>

          {report.review_rows.length > 0 && (
            <div className={styles.subBlock} data-testid="replace-preview-review">
              <p className={styles.subBlockTitle}>
                {tp(
                  'replaceSource.reviewTitle',
                  report.review_rows.length + report.review_rows_omitted,
                  {
                    count: formatNumber(
                      report.review_rows.length + report.review_rows_omitted,
                      0,
                    ),
                  },
                )}
              </p>
              <p className={styles.hint}>{t('replaceSource.reviewHint')}</p>
              <ul className={styles.reviewList}>
                {report.review_rows.map((row, idx) => {
                  const decision: ReplaceMatchDecision = staging
                    ? (options.match_overrides?.[row.row_id] ?? 'drop')
                    : (options.match_overrides?.[row.row_id] ?? row.decision);
                  return (
                    <li
                      key={row.row_id}
                      className={styles.reviewRow}
                      data-testid={`replace-review-row-${idx}`}
                      data-row-id={row.row_id}
                    >
                      <div className={styles.reviewRowTop}>
                        <span className={styles.reviewTags}>
                          <QBadge tone={decision === 'keep' ? 'accent' : 'warn'}>
                            {reviewKindLabel(row)}
                          </QBadge>
                          <span className={styles.reviewEvidence}>{reviewEvidenceLabel(row)}</span>
                        </span>
                        <QSegmentedControl<ReplaceMatchDecision>
                          value={decision}
                          options={decisionOptions(idx)}
                          ariaLabel={t('replaceSource.reviewDecisionLabel', {
                            label: row.old_label,
                          })}
                          disabled={disabled}
                          testId={`replace-review-decision-${idx}`}
                          onChange={(nextDecision) => onReviewDecision?.(row.row_id, nextDecision)}
                        />
                      </div>
                      <p className={styles.reviewLabels}>
                        {`${row.old_label} → ${row.candidate_new_label}`}
                      </p>
                      {row.old_context && (
                        <p className={styles.reviewContext}>{row.old_context}</p>
                      )}
                      {row.candidate_new_context && (
                        <p className={styles.reviewContext}>{`→ ${row.candidate_new_context}`}</p>
                      )}
                    </li>
                  );
                })}
              </ul>
              {report.review_rows_omitted > 0 && (
                <p className={styles.hint} data-testid="replace-preview-review-omitted">
                  {t('replaceSource.moreOmitted', {
                    count: formatNumber(report.review_rows_omitted, 0),
                  })}
                </p>
              )}
            </div>
          )}

          {report.added_chapters.length > 0 && (
            <div className={styles.subBlock} data-testid="replace-preview-added">
              <p className={styles.subBlockTitle}>
                {tp(
                  'replaceSource.addedChaptersTitle',
                  report.added_chapters.length + report.added_chapters_omitted,
                  {
                    count: formatNumber(
                      report.added_chapters.length + report.added_chapters_omitted,
                      0,
                    ),
                  },
                )}
              </p>
              <ul className={styles.itemList}>
                {report.added_chapters.map((title, idx) => (
                  <li key={`${title}-${idx}`}>{title}</li>
                ))}
                {report.added_chapters_omitted > 0 && (
                  <li>
                    {t('replaceSource.moreOmitted', {
                      count: formatNumber(report.added_chapters_omitted, 0),
                    })}
                  </li>
                )}
              </ul>
            </div>
          )}

          {report.removed_chapters.length > 0 && (
            <div className={styles.subBlock} data-testid="replace-preview-removed">
              <p className={styles.subBlockTitle}>
                {tp(
                  'replaceSource.removedChaptersTitle',
                  report.removed_chapters.length + report.removed_chapters_omitted,
                  {
                    count: formatNumber(
                      report.removed_chapters.length + report.removed_chapters_omitted,
                      0,
                    ),
                  },
                )}
              </p>
              <ul className={styles.itemList}>
                {report.removed_chapters.map((title, idx) => (
                  <li key={`${title}-${idx}`}>{title}</li>
                ))}
                {report.removed_chapters_omitted > 0 && (
                  <li>
                    {t('replaceSource.moreOmitted', {
                      count: formatNumber(report.removed_chapters_omitted, 0),
                    })}
                  </li>
                )}
              </ul>
            </div>
          )}

          {report.replaced_image_conflicts.length > 0 && (
            <div className={styles.subBlock} data-testid="replace-preview-image-conflicts">
              <p className={styles.subBlockTitle}>
                {tp(
                  'replaceSource.imageConflictsTitle',
                  report.replaced_image_conflicts.length + report.replaced_image_conflicts_omitted,
                  {
                    count: formatNumber(
                      report.replaced_image_conflicts.length +
                        report.replaced_image_conflicts_omitted,
                      0,
                    ),
                  },
                )}
              </p>
              {report.replaced_image_conflicts.map((conflict) => (
                <div key={conflict.asset_id} className={styles.detailRow}>
                  <span className={styles.monoId}>{conflict.asset_id}</span>
                  <QBadge
                    tone={
                      conflict.resolution === 'preserve_quire_replaced' ? 'ok' : 'warn'
                    }
                  >
                    {conflict.resolution === 'preserve_quire_replaced'
                      ? t('replaceSource.conflictKeptQuire')
                      : t('replaceSource.conflictOverwritten')}
                  </QBadge>
                </div>
              ))}
              {report.replaced_image_conflicts_omitted > 0 && (
                <p className={styles.hint} data-testid="replace-preview-image-conflicts-omitted">
                  {t('replaceSource.moreOmitted', {
                    count: formatNumber(report.replaced_image_conflicts_omitted, 0),
                  })}
                </p>
              )}
            </div>
          )}

          {report.chrome_assets.length > 0 && (
            <div className={styles.subBlock} data-testid="replace-preview-chrome-assets">
              <p className={styles.subBlockTitle}>
                {tp(
                  'replaceSource.chromeAssetsTitle',
                  report.chrome_assets.length + report.chrome_assets_omitted,
                  {
                    count: formatNumber(
                      report.chrome_assets.length + report.chrome_assets_omitted,
                      0,
                    ),
                  },
                )}
              </p>
              {report.chrome_assets.map((item) => {
                const meta = chromeActionMeta(item.action);
                return (
                  <div key={item.original_asset_id} className={styles.detailRow}>
                    <span className={styles.monoId}>
                      {item.target_asset_id && item.target_asset_id !== item.original_asset_id
                        ? `${item.original_asset_id} → ${item.target_asset_id}`
                        : item.original_asset_id}
                    </span>
                    <QBadge tone={meta.tone}>{meta.label}</QBadge>
                  </div>
                );
              })}
              {report.chrome_assets_omitted > 0 && (
                <p className={styles.hint} data-testid="replace-preview-chrome-assets-omitted">
                  {t('replaceSource.moreOmitted', {
                    count: formatNumber(report.chrome_assets_omitted, 0),
                  })}
                </p>
              )}
            </div>
          )}

          {hasStructuralLosses(report) && (
            <div className={styles.subBlock} data-testid="replace-preview-losses">
              {report.lost_containers.length > 0 && (
                <>
                  <p className={styles.subBlockTitle}>
                    {tp(
                      'replaceSource.lostContainersTitle',
                      report.lost_containers.length + report.lost_containers_omitted,
                      {
                        count: formatNumber(
                          report.lost_containers.length + report.lost_containers_omitted,
                          0,
                        ),
                      },
                    )}
                  </p>
                  <ul className={styles.itemList}>
                    {report.lost_containers.map((item, idx) => (
                      <li key={`${item}-${idx}`}>{item}</li>
                    ))}
                    {report.lost_containers_omitted > 0 && (
                      <li>
                        {t('replaceSource.moreOmitted', {
                          count: formatNumber(report.lost_containers_omitted, 0),
                        })}
                      </li>
                    )}
                  </ul>
                </>
              )}

              {report.lost_user_renames_or_exclusions.length > 0 && (
                <>
                  <p className={styles.subBlockTitle}>
                    {tp(
                      'replaceSource.lostMetadataTitle',
                      report.lost_user_renames_or_exclusions.length +
                        report.lost_user_renames_or_exclusions_omitted,
                      {
                        count: formatNumber(
                          report.lost_user_renames_or_exclusions.length +
                            report.lost_user_renames_or_exclusions_omitted,
                          0,
                        ),
                      },
                    )}
                  </p>
                  <ul className={styles.itemList}>
                    {report.lost_user_renames_or_exclusions.map((item, idx) => (
                      <li key={`${item}-${idx}`}>{item}</li>
                    ))}
                    {report.lost_user_renames_or_exclusions_omitted > 0 && (
                      <li>
                        {t('replaceSource.moreOmitted', {
                          count: formatNumber(report.lost_user_renames_or_exclusions_omitted, 0),
                        })}
                      </li>
                    )}
                  </ul>
                </>
              )}

              {report.added_pages_dropped.length > 0 && (
                <>
                  <p className={styles.subBlockTitle}>
                    {tp(
                      'replaceSource.droppedAddedPagesTitle',
                      report.added_pages_dropped.length + report.added_pages_dropped_omitted,
                      {
                        count: formatNumber(
                          report.added_pages_dropped.length + report.added_pages_dropped_omitted,
                          0,
                        ),
                      },
                    )}
                  </p>
                  <ul className={styles.itemList}>
                    {report.added_pages_dropped.map((item, idx) => (
                      <li key={`${item}-${idx}`}>{item}</li>
                    ))}
                    {report.added_pages_dropped_omitted > 0 && (
                      <li>
                        {t('replaceSource.moreOmitted', {
                          count: formatNumber(report.added_pages_dropped_omitted, 0),
                        })}
                      </li>
                    )}
                  </ul>
                </>
              )}
            </div>
          )}

          {!report.undo_available && (
            <div
              className={styles.warnBanner}
              role="status"
              data-testid="replace-preview-undo-warning"
            >
              <TriangleAlert size={15} className={styles.warnIcon} />
              <span>
                {report.undo_warning
                  ? formatStructuredWarning(report.undo_warning, i18n)
                  : t('replaceSource.undoUnavailable')}
              </span>
            </div>
          )}

          {importWarningLines.length > 0 && (
            <div
              className={styles.warnCard}
              role="status"
              data-testid="replace-preview-import-warnings"
            >
              <span className={styles.warnCardTitle}>
                <TriangleAlert size={14} />
                <span>
                  {tp('replaceSource.importWarningsTitle', importWarningLines.length, {
                    count: formatNumber(importWarningLines.length, 0),
                  })}
                </span>
              </span>
              <ul className={styles.itemList}>
                {importWarningLines.map((line, idx) => (
                  <li key={idx}>{line}</li>
                ))}
              </ul>
            </div>
          )}

          {importNoteLines.length > 0 && (
            <div
              className={styles.infoNoteCard}
              role="note"
              data-testid="replace-preview-import-notes"
            >
              <span className={styles.infoNoteCardTitle}>
                <Info size={14} />
                <span>
                  {tp('replaceSource.importNotesTitle', importNoteLines.length, {
                    count: formatNumber(importNoteLines.length, 0),
                  })}
                </span>
              </span>
              <ul className={styles.itemList}>
                {importNoteLines.map((line, idx) => (
                  <li key={idx}>{line}</li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
