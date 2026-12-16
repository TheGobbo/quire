import { useRef, useState } from 'react';
import type { LocalAssetListing, QuarantinedFontEntry } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import { X } from '@/ui/icons';

/** Label for a quarantined font: its file or archive entry name, else a short digest. */
export function quarantinedFontLabel(entry: { name: string; digest: string }): string {
  return entry.name || entry.digest.slice(0, 12);
}

/**
 * Library fonts that are not quarantined, since a quarantined file is listed once, in the
 * turned-off block. Matches by digest, so a healthy library file never hides behind a
 * quarantined archive font of the same name; by name only for a host without digests.
 */
export function libraryFontsOutsideQuarantine(listing: LocalAssetListing | null | undefined): string[] {
  const fonts = listing?.fonts ?? [];
  const quarantined = listing?.quarantined_fonts ?? [];
  if (quarantined.length === 0) return fonts;
  const digests = listing?.font_digests;
  if (digests) {
    const quarantinedDigests = new Set(quarantined.map((e) => e.digest.toLowerCase()));
    return fonts.filter((f) => {
      const digest = digests[f];
      return !digest || !quarantinedDigests.has(digest.toLowerCase());
    });
  }
  const fold = (name: string) => name.normalize('NFC').toLowerCase();
  const names = new Set(quarantined.filter((e) => e.name).map((e) => fold(e.name)));
  return fonts.filter((f) => !names.has(fold(f)));
}

/** Remove deletes a file from Quire's library; an OS font is not Quire's to delete. */
export function canRemoveQuarantinedFont(canRemove: boolean, entry: QuarantinedFontEntry): boolean {
  return canRemove && !entry.is_system_font;
}

export interface PendingQuarantinedRemoval {
  libraryRevision?: string;
  digest: string;
  label: string;
}

/** Confirms removing a quarantined font. Stays open when the removal reports failure. */
export function QuarantinedFontRemoveConfirm({
  pending,
  testId,
  onClose,
  removeQuarantinedFont,
}: {
  pending: PendingQuarantinedRemoval | null;
  testId: string;
  onClose: () => void;
  removeQuarantinedFont: (digest: string, label: string, libraryRevision?: string) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [removing, setRemoving] = useState(false);
  const removingRef = useRef(false);
  const confirm = async () => {
    if (!pending || removingRef.current) return;
    removingRef.current = true;
    setRemoving(true);
    try {
      if (await removeQuarantinedFont(pending.digest, pending.label, pending.libraryRevision)) onClose();
    } finally {
      removingRef.current = false;
      setRemoving(false);
    }
  };
  return (
    <QDialog
      open={Boolean(pending)}
      onOpenChange={(open) => {
        if (!open && !removingRef.current) onClose();
      }}
      title={t('fontQuarantine.removeTitle')}
      size="sm"
      testId={testId}
      confirm
      footer={
        <>
          <QButton variant="secondary" size="sm" disabled={removing} onClick={onClose}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="danger"
            size="sm"
            testId={`${testId}-remove`}
            busy={removing}
            onClick={() => void confirm()}
          >
            {t('common.remove')}
          </QButton>
        </>
      }
    >
      {pending && (
        <p className={styles.preflightLead}>
          {t('fontQuarantine.removeBody', { name: pending.label })}
        </p>
      )}
    </QDialog>
  );
}

/**
 * Notice for fonts the host turned off after an engine crash while they were in use. Shown on
 * the welcome view too, since the quarantine is decided at boot before any book is open.
 */
export function QuarantinedFontBanner() {
  const { t, tp } = useI18n();
  const { quarantined, libraryRevision, canRemove, reenableQuarantinedFont, removeQuarantinedFont, setAssetsOpen } =
    useStudioShallow((s) => ({
      quarantined: s.localAssets?.quarantined_fonts,
      libraryRevision: s.localAssets?.library_revision,
      canRemove: Boolean(s.client?.removeLocalAsset),
      reenableQuarantinedFont: s.reenableQuarantinedFont,
      removeQuarantinedFont: s.removeQuarantinedFont,
      setAssetsOpen: s.setAssetsOpen,
    }));
  const [dismissedKey, setDismissedKey] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [pendingRemoval, setPendingRemoval] = useState<PendingQuarantinedRemoval | null>(null);
  const entries = quarantined ?? [];
  if (entries.length === 0) return null;
  const key = entries.map((e) => e.digest).join('|');
  if (dismissedKey === key) return null;
  const labels = entries.map(quarantinedFontLabel);
  const names =
    labels.length > 2
      ? t('fontQuarantine.namesMore', {
          names: labels.slice(0, 2).join(', '),
          count: labels.length - 2,
        })
      : labels.join(', ');
  const single = entries.length === 1 ? entries[0] : null;
  const run = async (action: () => Promise<boolean>) => {
    setBusy(true);
    try {
      await action();
    } finally {
      setBusy(false);
    }
  };
  return (
    <div
      className={`${styles.banner} ${styles.bannerWarn} ${styles.inlineBanner}`}
      role="status"
      data-testid="quarantined-font-banner"
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
        <strong>{tp('fontQuarantine.title', entries.length, { names })}</strong>
        <span style={{ fontSize: 'var(--q-text-xs)' }}>
          {tp('fontQuarantine.body', entries.length, { names })}
        </span>
      </div>
      <div className={styles.ribbonRow}>
        {single ? (
          <>
            <QButton
              variant="secondary"
              size="xs"
              testId="btn-quarantined-font-reenable"
              disabled={busy}
              ariaLabel={t('fontQuarantine.reenableAria', { name: labels[0] })}
              title={t('fontQuarantine.reenableTip')}
              onClick={() =>
                void run(() => reenableQuarantinedFont(single.digest, labels[0]))
              }
            >
              {t('fontQuarantine.reenable')}
            </QButton>
            {canRemoveQuarantinedFont(canRemove, single) && (
              <QButton
                variant="ghost"
                size="xs"
                testId="btn-quarantined-font-remove"
                disabled={busy}
                ariaLabel={t('assets.removeFontAria', { name: labels[0] })}
                onClick={() => setPendingRemoval({ digest: single.digest, label: labels[0], libraryRevision })}
              >
                {t('common.remove')}
              </QButton>
            )}
          </>
        ) : (
          <QButton
            variant="secondary"
            size="xs"
            testId="btn-quarantined-font-manage"
            onClick={() => setAssetsOpen(true)}
          >
            {t('fontQuarantine.manage')}
          </QButton>
        )}
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={13} />}
          ariaLabel={t('common.dismissNotice')}
          onClick={() => setDismissedKey(key)}
        />
      </div>
      <QuarantinedFontRemoveConfirm
        pending={pendingRemoval}
        testId="quarantined-font-remove-confirm"
        onClose={() => setPendingRemoval(null)}
        removeQuarantinedFont={removeQuarantinedFont}
      />
    </div>
  );
}
