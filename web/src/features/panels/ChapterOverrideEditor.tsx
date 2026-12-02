import { Eraser } from '@/ui/icons';
import { useState } from 'react';
import type { ChapterOverride } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { QBadge, QButton, QNumberInput, QSelect } from '@/ui';
import { inferInitialLetter } from './inspectorWarnings';

export function ChapterOverrideEditor({
  nodeId,
  saved,
  seed,
  initials,
  openingLetter,
  disabled = false,
  onSave,
  onClear,
}: {
  nodeId: number;
  saved: ChapterOverride | undefined;
  seed?: { leading_delta_pt: number; tracking_em: number };
  initials: string[];
  openingLetter: string | null;
  disabled?: boolean;
  onSave: (override: ChapterOverride | null) => Promise<void>;
  onClear: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [leadingDelta, setLeadingDelta] = useState(
    seed?.leading_delta_pt ?? saved?.leading_delta_pt ?? 0,
  );
  const [trackingEm, setTrackingEm] = useState(seed?.tracking_em ?? saved?.tracking_em ?? 0);
  const [dropCapAsset, setDropCapAsset] = useState(saved?.drop_cap_asset ?? '');
  const [busy, setBusy] = useState(false);

  const sortedInitials = [...initials].sort((a, b) => {
    const aMatch = openingLetter && inferInitialLetter(a) === openingLetter ? 0 : 1;
    const bMatch = openingLetter && inferInitialLetter(b) === openingLetter ? 0 : 1;
    return aMatch - bMatch || a.localeCompare(b);
  });
  const dropCapOptions = [
    { value: '', label: t('inspector.overrideDefault') },
    ...sortedInitials.map((id) => {
      const ch = inferInitialLetter(id);
      const matches = Boolean(openingLetter && ch === openingLetter);
      return {
        value: id,
        label: matches && openingLetter ? t('inspector.overrideMatches', { id, letter: openingLetter }) : id,
      };
    }),
  ];
  if (dropCapAsset && !initials.includes(dropCapAsset)) {
    dropCapOptions.push({ value: dropCapAsset, label: dropCapAsset });
  }

  const chosenLetter = dropCapAsset ? inferInitialLetter(dropCapAsset) : null;
  const letterMismatch = Boolean(
    openingLetter && dropCapAsset && chosenLetter && chosenLetter !== openingLetter,
  );
  const atLimit =
    Math.abs(leadingDelta) >= 4 - 1e-6 ||
    trackingEm <= -0.1 + 1e-6 ||
    trackingEm >= 0.2 - 1e-6;

  const isDefault =
    Math.abs(leadingDelta) < 1e-6 && Math.abs(trackingEm) < 1e-6 && !dropCapAsset.trim();

  const handleApply = async () => {
    setBusy(true);
    try {
      await onSave(
        isDefault
          ? null
          : {
              leading_delta_pt: leadingDelta,
              tracking_em: trackingEm,
              drop_cap_asset: dropCapAsset.trim() || null,
            },
      );
    } finally {
      setBusy(false);
    }
  };

  const isBusy = busy || disabled;

  const handleClear = async () => {
    setBusy(true);
    try {
      await onClear();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <div className={styles.overrideFormRow} data-testid={`override-editor-${nodeId}`}>
        <QNumberInput
          label={t('inspector.overrideLeading')}
          value={leadingDelta}
          min={-4}
          max={4}
          step={0.05}
          unit="pt"
          width={54}
          testId="override-leading-delta"
          onChange={setLeadingDelta}
        />
        <QNumberInput
          label={t('inspector.overrideTracking')}
          value={trackingEm}
          min={-0.1}
          max={0.2}
          step={0.005}
          unit="em"
          width={58}
          testId="override-tracking-em"
          onChange={setTrackingEm}
        />
        <QSelect
          label={t('inspector.overrideDropCap')}
          value={dropCapAsset}
          minWidth={154}
          testId="override-drop-cap"
          options={dropCapOptions}
          onChange={setDropCapAsset}
        />
        {openingLetter && (
          <QBadge tone="neutral" testId="override-opening-letter">
            {t('inspector.overrideStartsWith', { letter: openingLetter })}
          </QBadge>
        )}
        <QButton
          variant="primary"
          size="xs"
          disabled={isBusy}
          testId="override-apply-btn"
          onClick={() => void handleApply()}
        >
          {t('common.apply')}
        </QButton>
        {saved && (
          <QButton
            variant="ghost"
            size="xs"
            disabled={isBusy}
            icon={<Eraser size={12} />}
            testId="override-reset-btn"
            onClick={() => void handleClear()}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {letterMismatch && openingLetter && (
        <span
          className={styles.optHint}
          style={{ color: 'var(--q-warn)' }}
          data-testid="override-letter-mismatch"
        >
          {t('inspector.overrideLetterMismatch', {
            chapterLetter: openingLetter,
            assetId: dropCapAsset,
          })}
        </span>
      )}
      {atLimit && (
        <span className={styles.optHint} data-testid="override-range-hint">
          {t('inspector.overrideRangeHint')}
        </span>
      )}
    </div>
  );
}
