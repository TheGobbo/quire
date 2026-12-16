import { useId, useMemo } from 'react';
import type { ImageDiagnostic } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { previewLinkAttrs, QBadge, QButton, QInput } from '@/ui';
import { RotateCcw } from '@/ui/icons';
import type { ImagePreviewLink } from './illustrationsModel';
import { type IllustrationCaptions, SINGLE_CAPTION_KEY } from './useIllustrationCaptions';
import styles from './Illustrations.module.css';

export interface IllustrationsCaptionFieldProps {
  item: ImageDiagnostic;
  captions: IllustrationCaptions;
  disabled: boolean;
  /** Called on every keystroke so the stage can follow the page view. */
  onEdit: () => void;
}

/**
 * Caption editor for the Layout tab: one field for a single-use image, one row per occurrence
 * for an image used in several places. Commit-on-blur / Enter / selection / close; no Save button.
 */
export function IllustrationsCaptionField({
  item,
  captions,
  disabled,
  onEdit,
}: IllustrationsCaptionFieldProps) {
  const { t, formatNumber } = useI18n();
  const captionInputId = useId();
  const captionErrorId = useId();
  const { drafts, errors, registerInput, editDraft, commitCaption, resetCaption } = captions;

  const occurrences = item.occurrences ?? [];
  const isMultiOccurrence = occurrences.length > 1;
  const imagePages = useStudioSelector((s) => s.diagnostics?.image_pages);
  const titleCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const occ of item.occurrences ?? []) {
      counts.set(occ.node_title, (counts.get(occ.node_title) ?? 0) + 1);
    }
    return counts;
  }, [item.occurrences]);
  const singleOcc = occurrences[0] ?? null;
  const sourceCaption = singleOcc?.source_caption ?? item.source_caption ?? '';
  const savedCaption = singleOcc?.caption_override ?? item.caption_override ?? sourceCaption;
  const shownCaption = drafts[SINGLE_CAPTION_KEY] ?? savedCaption;
  const singleCaptionError = errors[SINGLE_CAPTION_KEY] ?? null;
  const hasCaptionOverride =
    (singleOcc?.caption_override ?? item.caption_override ?? null) !== null;

  return (
    <div className={styles.captionField} {...previewLinkAttrs<ImagePreviewLink>('caption')}>
      <div className={styles.captionLabelLine}>
        <label
          htmlFor={isMultiOccurrence ? `${captionInputId}-0` : captionInputId}
          className={styles.fieldLabelText}
        >
          {t('images.caption')}
        </label>
        <span className={styles.captionReasonSlot}>
          {isMultiOccurrence && (
            <QBadge tone="neutral" testId="image-usage-badge">
              {t('images.usedInPlaces', { count: formatNumber(occurrences.length, 0) })}
            </QBadge>
          )}
          {!isMultiOccurrence && singleCaptionError && (
            <span
              id={captionErrorId}
              className={`${styles.compactNote} ${styles.compactNoteError}`}
              role="note"
              tabIndex={0}
              data-q-tip={singleCaptionError}
              data-testid="image-caption-error"
            >
              {t('images.captionNotSaved')}
            </span>
          )}
        </span>
      </div>
      {isMultiOccurrence ? (
        <div className={styles.captionOccurrencesList} data-testid="image-caption-occurrences">
          {occurrences.map((occ, idx) => {
            const occKey = occ.occurrence_key;
            const occSource = occ.source_caption ?? '';
            const occSaved = occ.caption_override ?? occSource;
            const occShown = drafts[occKey] ?? occSaved;
            const occError = errors[occKey] ?? null;
            const occHasOverride = (occ.caption_override ?? null) !== null;
            const occInputId = `${captionInputId}-${idx}`;
            const occErrorId = `${captionErrorId}-${idx}`;
            const page = imagePages?.[occKey];
            const placement = captions.inactivePlacements.get(occKey)?.label ?? [
              page ? t('canvas.pageNum', { page: formatNumber(page, 0) }) : null,
              occ.effective_dpi != null ? t('images.dpiValue', { dpi: Math.floor(occ.effective_dpi) }) : null,
            ].filter(Boolean).join(' · ');
            const baseLabel =
              occ.node_title.trim() ||
              t('images.occurrenceLabel', { index: formatNumber(idx + 1, 0) });
            const occLabel =
              (titleCounts.get(occ.node_title) ?? 0) > 1
                ? `${baseLabel} (${t('images.occurrenceLabel', { index: formatNumber(idx + 1, 0) })})`
                : baseLabel;
            return (
              <div
                key={occKey}
                className={styles.captionOccurrenceRow}
                data-occurrence-key={occKey}
                onFocusCapture={() => captions.setActiveOccurrenceKey(occKey)}
              >
                <div className={styles.captionOccurrenceMeta}>
                  <label htmlFor={occInputId} className={styles.captionOccurrenceLabel} data-q-tip={occLabel}>
                    {occLabel}
                  </label>
                  {placement && !occError && <span className={styles.captionLocation}>{placement}</span>}
                  {occError && (
                    <span
                      id={occErrorId}
                      className={`${styles.compactNote} ${styles.compactNoteError}`}
                      role="note"
                      tabIndex={0}
                      data-q-tip={occError}
                      data-testid={idx === 0 ? 'image-caption-error' : `image-caption-error-${idx}`}
                    >
                      {t('images.captionNotSaved')}
                    </span>
                  )}
                </div>
                <div className={styles.captionInputRow}>
                  <QInput
                    id={occInputId}
                    inputRef={(el) => registerInput(occKey, el)}
                    value={occShown}
                    placeholder={
                      occSource
                        ? t('images.captionPlaceholderEdit')
                        : t('images.captionPlaceholderAdd')
                    }
                    disabled={disabled}
                    invalid={occError !== null}
                    ariaLabel={`${t('images.caption')} (${occLabel})${placement ? `, ${placement}` : ''}`}
                    ariaDescribedBy={occError ? occErrorId : undefined}
                    title={t('images.captionTip')}
                    testId={idx === 0 ? 'image-caption-input' : `image-caption-input-${idx}`}
                    className={styles.captionInputGrow}
                    onChange={(next) => {
                      onEdit();
                      captions.setActiveOccurrenceKey(occKey);
                      editDraft(occKey, next);
                    }}
                    onBlur={() => void commitCaption(occKey)}
                    onEnter={() => void commitCaption(occKey)}
                  />
                  <QButton
                    variant="secondary"
                    size="xs"
                    icon={<RotateCcw size={13} />}
                    disabled={disabled || !occHasOverride}
                    ariaLabel={`${t('images.captionReset')} (${occLabel})`}
                    title={t('images.captionResetTip')}
                    testId={idx === 0 ? 'image-caption-reset' : `image-caption-reset-${idx}`}
                    onClick={() => resetCaption(occKey)}
                  />
                </div>
              </div>
            );
          })}
        </div>
      ) : (
        <div className={styles.captionInputRow}>
          <QInput
            id={captionInputId}
            inputRef={(el) => registerInput(SINGLE_CAPTION_KEY, el)}
            value={shownCaption}
            placeholder={
              sourceCaption ? t('images.captionPlaceholderEdit') : t('images.captionPlaceholderAdd')
            }
            disabled={disabled}
            invalid={singleCaptionError !== null}
            ariaLabel={t('images.caption')}
            ariaDescribedBy={singleCaptionError ? captionErrorId : undefined}
            title={t('images.captionTip')}
            testId="image-caption-input"
            className={styles.captionInputGrow}
            onChange={(next) => {
              onEdit();
              editDraft(SINGLE_CAPTION_KEY, next);
            }}
            onBlur={() => void commitCaption(SINGLE_CAPTION_KEY)}
            onEnter={() => void commitCaption(SINGLE_CAPTION_KEY)}
          />
          <QButton
            variant="secondary"
            size="xs"
            icon={<RotateCcw size={13} />}
            disabled={disabled || !hasCaptionOverride}
            ariaLabel={t('images.captionReset')}
            title={t('images.captionResetTip')}
            testId="image-caption-reset"
            onClick={() => resetCaption(SINGLE_CAPTION_KEY)}
          />
        </div>
      )}
    </div>
  );
}
