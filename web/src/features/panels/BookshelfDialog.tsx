import { BookMarked, FolderOpen, History, RefreshCw, Save, Trash2 } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import type { BookshelfEntry } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { type Translate, useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput } from '@/ui';

/** Locale and time zone for checkpoint times. Both default to the viewer's own. */
export interface CheckpointTimeOptions {
  locale?: string;
  timeZone?: string;
}

type StampFormat = (unixSeconds: number, includeSeconds: boolean) => string | null;

/** Formats like the entry's saved time (`dateFormat` in `@/i18n`), with seconds on request. */
function checkpointStampFormat({ locale, timeZone }: CheckpointTimeOptions): StampFormat {
  const build = (timeStyle: 'short' | 'medium') =>
    new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle, timeZone });
  const minutes = build('short');
  const seconds = build('medium');
  return (unixSeconds, includeSeconds) => {
    const date = new Date(unixSeconds * 1000);
    if (Number.isNaN(date.getTime())) return null;
    return (includeSeconds ? seconds : minutes).format(date);
  };
}

/** Checkpoint names carry a UTC time: `YYYYMMDD-HHMMSS[-tag]` or `cp-<unix>[-<seq>]-<tag>`. */
function parseCheckpointName(base: string): { unixSeconds: number; tag: string | null } | null {
  const dated = /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})(?:-(.+))?$/.exec(base);
  if (dated) {
    const [y, mo, d, h, mi, sec] = dated.slice(1, 7).map(Number);
    return { unixSeconds: Date.UTC(y, mo - 1, d, h, mi, sec) / 1000, tag: dated[7] ?? null };
  }
  const cp = /^cp-(\d+)-(?:\d+-)?(.+)$/.exec(base);
  if (cp) return { unixSeconds: Number(cp[1]), tag: cp[2] === 'auto' ? null : cp[2] };
  return null;
}

function formatCheckpointLabel(raw: string, includeSeconds: boolean, stamp: StampFormat): string {
  const base = raw.replace(/\.quire$/i, '');
  const parsed = parseCheckpointName(base);
  const time = parsed ? stamp(parsed.unixSeconds, includeSeconds) : null;
  if (!parsed || time === null) return base;
  return parsed.tag ? `${parsed.tag} (${time})` : time;
}

/** Body of the delete confirmation. A book with no checkpoints does not mention them. */
export function deleteConfirmBody(
  t: Translate,
  entry: Pick<BookshelfEntry, 'title' | 'checkpoints'>,
): string {
  return entry.checkpoints.length > 0
    ? t('bookshelf.deleteConfirmBody', {
        title: entry.title,
        checkpoints: entry.checkpoints.length,
      })
    : t('bookshelf.deleteConfirmBodyNoCheckpoints', { title: entry.title });
}

/**
 * Formats checkpoint button labels for one book, in the viewer's locale and time zone like the
 * entry's saved time. Uses compact minute precision when unique, adds seconds when multiple
 * checkpoints fall in the same minute, and appends an ordinal only if timestamps still collide to
 * the second.
 */
export function formatCheckpointLabels(
  checkpoints: readonly string[],
  options: CheckpointTimeOptions = {},
): string[] {
  const stamp = checkpointStampFormat(options);
  const minuteLabels = checkpoints.map((cp) => formatCheckpointLabel(cp, false, stamp));
  const minuteCounts = new Map<string, number>();
  for (const label of minuteLabels) {
    minuteCounts.set(label, (minuteCounts.get(label) ?? 0) + 1);
  }
  const secondLabels = checkpoints.map((cp, idx) =>
    (minuteCounts.get(minuteLabels[idx]) ?? 0) > 1
      ? formatCheckpointLabel(cp, true, stamp)
      : minuteLabels[idx],
  );
  const secondCounts = new Map<string, number>();
  for (const label of secondLabels) {
    secondCounts.set(label, (secondCounts.get(label) ?? 0) + 1);
  }
  const seen = new Map<string, number>();
  return secondLabels.map((label) => {
    if ((secondCounts.get(label) ?? 0) <= 1) return label;
    const n = (seen.get(label) ?? 0) + 1;
    seen.set(label, n);
    return `${label} (#${n})`;
  });
}

export function BookshelfDialog() {
  const { t, tp, locale, formatDate, formatNumber } = useI18n();
  const {
    runtime,
    structure,
    textDraftCount,
    bookshelfOpen,
    setBookshelfOpen,
    bookshelf,
    refreshBookshelf,
    saveToBookshelf,
    openFromBookshelf,
    deleteFromBookshelf,
    exportArchive,
    setRoute,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    structure: s.structure,
    textDraftCount: Object.keys(s.textDrafts).length,
    bookshelfOpen: s.bookshelfOpen,
    setBookshelfOpen: s.setBookshelfOpen,
    bookshelf: s.bookshelf,
    refreshBookshelf: s.refreshBookshelf,
    saveToBookshelf: s.saveToBookshelf,
    openFromBookshelf: s.openFromBookshelf,
    deleteFromBookshelf: s.deleteFromBookshelf,
    exportArchive: s.exportArchive,
    setRoute: s.setRoute,
  }));

  const [label, setLabelText] = useState('');
  const [labelDirty, setLabelDirty, isLabelDirty] = useDirtyState();
  const setLabel = (next: string) => {
    setLabelText(next);
    setLabelDirty(next.trim().length > 0);
  };
  const dirtyGuard = useDirtyGuard(labelDirty, () => setLabel(''), isLabelDirty);
  const [pendingDelete, setPendingDelete] = useState<BookshelfEntry | null>(null);
  // The ref stops a double-click from saving two checkpoints before the disabled state renders.
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const canBookshelf = runtime?.capabilities.bookshelf ?? false;

  useEffect(() => {
    if (bookshelfOpen && canBookshelf) {
      void refreshBookshelf();
    }
  }, [bookshelfOpen, canBookshelf, refreshBookshelf]);

  return (
    <>
      <QDialog
        open={bookshelfOpen}
      onOpenChange={setBookshelfOpen}
      title={t('bookshelf.title')}
      wide
      testId="bookshelf-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <>
          {canBookshelf && (
            <QButton
              variant="secondary"
              size="sm"
              ariaLabel={t('bookshelf.refreshAria')}
              icon={<RefreshCw size={14} />}
              onClick={() => void refreshBookshelf()}
            >
              {t('common.refresh')}
            </QButton>
          )}
          <QButton variant="secondary" size="sm" onClick={requestClose}>
            {t('common.close')}
          </QButton>
        </>
      )}
    >
      {({ requestGuard }) => !canBookshelf ? (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
          <div className={`${styles.banner} ${styles.bannerWarn}`}>
            <span>{t('bookshelf.browserNotice')}</span>
          </div>
          <div className={styles.ribbonRow}>
            {structure && (
              <QButton variant="primary" size="sm" onClick={() => void exportArchive()}>
                {t('file.exportArchive')}
              </QButton>
            )}
            <QButton
              variant="secondary"
              size="sm"
              onClick={() => {
                setBookshelfOpen(false);
                setRoute('download');
              }}
            >
              {t('file.downloadNative')}
            </QButton>
          </div>
          {structure && textDraftCount > 0 && (
            <p
              role="note"
              data-testid="bookshelf-unsaved-drafts-note"
              className={`${styles.optHint} ${styles.optHintWarn}`}
            >
              {tp('edit.unsavedDraftsExcluded', textDraftCount)}
            </p>
          )}
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          {structure && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              <div className={styles.banner}>
                <div style={{ flex: 1 }}>
                  <QInput
                    label={t('bookshelf.saveLabel')}
                    value={label}
                    onChange={setLabel}
                    placeholder={t('bookshelf.savePlaceholder')}
                    testId="bookshelf-label-input"
                  />
                </div>
                <QButton
                  variant="primary"
                  size="sm"
                  icon={<Save size={14} />}
                  testId="bookshelf-save-btn"
                  disabled={saving}
                  onClick={async () => {
                    if (savingRef.current) return;
                    savingRef.current = true;
                    setSaving(true);
                    try {
                      const ok = await saveToBookshelf(undefined, label.trim() || undefined);
                      if (ok) setLabel('');
                    } finally {
                      savingRef.current = false;
                      setSaving(false);
                    }
                  }}
                >
                  {t('bookshelf.saveButton')}
                </QButton>
              </div>
              {textDraftCount > 0 && (
                <p
                  role="note"
                  data-testid="bookshelf-unsaved-drafts-note"
                  className={`${styles.optHint} ${styles.optHintWarn}`}
                >
                  {tp('edit.unsavedDraftsExcluded', textDraftCount)}
                </p>
              )}
            </div>
          )}

          {bookshelf.length === 0 ? (
            <div style={{ fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-muted)' }}>
              {t('bookshelf.empty')}
            </div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              {bookshelf.map((entry) => (
                <div
                  key={entry.project_id}
                  className={styles.blockCard}
                  data-testid={`bookshelf-entry-${entry.project_id}`}
                >
                  <div className={styles.blockCardHeader}>
                    <div className={styles.ribbonRow} style={{ flexWrap: 'wrap', minWidth: 0 }}>
                      <BookMarked size={15} />
                      <h3
                        className={styles.optSectionTitle}
                        style={{ fontSize: 'var(--q-text-md)', overflowWrap: 'anywhere' }}
                      >
                        {entry.title}
                      </h3>
                      {entry.source_kind === 'pdf' && <QBadge tone="accent">PDF</QBadge>}
                      <QBadge tone="neutral">{entry.project_id}</QBadge>
                    </div>
                    <div className={styles.ribbonRow}>
                      <QButton
                        variant="secondary"
                        size="xs"
                        icon={<FolderOpen size={13} />}
                        testId={`bookshelf-open-${entry.project_id}`}
                        onClick={() => requestGuard(() => void openFromBookshelf(entry.project_id))}
                      >
                        {t('bookshelf.openLatest')}
                      </QButton>
                      <QButton
                        variant="danger"
                        size="xs"
                        icon={<Trash2 size={13} />}
                        testId={`bookshelf-delete-${entry.project_id}`}
                        agentConfirm={t('bookshelf.deleteConfirmAgent', { title: entry.title })}
                        onClick={() => setPendingDelete(entry)}
                      >
                        {t('common.delete')}
                      </QButton>
                    </div>
                  </div>

                  <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
                    {entry.authors.join(', ') || t('bookshelf.unknownAuthor')} ·{' '}
                    {entry.source_kind === 'pdf'
                      ? t('bookshelf.pdfPages', { pages: formatNumber(entry.page_count ?? 0, 0) })
                      : t('bookshelf.epubSummary', {
                          volumes: entry.volume_count,
                          words: formatNumber(entry.total_words, 0),
                        })}{' '}
                    ·{' '}
                    {t('bookshelf.sizeKb', {
                      size: formatNumber(Math.max(1, Math.round(entry.archive_bytes / 1024)), 0),
                    })}{' '}
                    ·{' '}
                    {formatDate(entry.saved_at_unix)}
                  </div>

                  {entry.checkpoints.length > 0 && (() => {
                    const checkpointLabels = formatCheckpointLabels(entry.checkpoints, { locale });
                    return (
                      <div className={styles.formRow}>
                        <span
                          style={{
                            fontSize: 'var(--q-text-xs)',
                            color: 'var(--q-ink-muted)',
                            display: 'inline-flex',
                            alignItems: 'center',
                            gap: 4,
                          }}
                        >
                          <History size={12} />{' '}
                          {t('common.colonLabel', { a: t('bookshelf.checkpoints') })}
                        </span>
                        {entry.checkpoints.map((cp, idx) => (
                          <QButton
                            key={cp}
                            variant="ghost"
                            size="xs"
                            title={cp}
                            onClick={() =>
                              requestGuard(() => void openFromBookshelf(entry.project_id, cp))
                            }
                          >
                            {t('common.colonPair', {
                              a: t('bookshelf.restoreCheckpoint'),
                              b: checkpointLabels[idx],
                            })}
                          </QButton>
                        ))}
                      </div>
                    );
                  })()}
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </QDialog>

    <QDialog
      open={Boolean(pendingDelete)}
      onOpenChange={(open) => {
        if (!open) setPendingDelete(null);
      }}
      title={t('bookshelf.deleteConfirmTitle')}
      size="sm"
      confirm
      testId="bookshelf-delete-confirm"
      footer={
        pendingDelete && (
          <>
            <QButton variant="secondary" size="sm" onClick={() => setPendingDelete(null)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="danger"
              size="sm"
              testId="confirm-delete-bookshelf"
              onClick={() => {
                const target = pendingDelete;
                setPendingDelete(null);
                void deleteFromBookshelf(target.project_id);
              }}
            >
              {t('common.delete')}
            </QButton>
          </>
        )
      }
    >
      {pendingDelete && (
        <p className={styles.preflightLead}>
          {deleteConfirmBody(t, pendingDelete)}
        </p>
      )}
    </QDialog>
    </>
  );
}
