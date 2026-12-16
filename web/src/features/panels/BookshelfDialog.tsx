import {
  ChevronDown,
  ChevronUp,
  Copy,
  Download,
  FolderOpen,
  History,
  RefreshCw,
  Save,
  Trash2,
} from '@/ui/icons';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { formatByteSize } from '@/client/humanizeError';
import { resolveShelfUsage, type ShelfEntry } from '@/client/shelf';
import styles from '@/components/studio.module.css';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { type ShelfOrder, useShelfOrder } from '@/features/useShelfOrder';
import { type Translate, useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  QInput,
  QSectionHeading,
  QSegmentedControl,
  scrollElementIntoContainer,
  usePhoneLayout,
} from '@/ui';
import shelfStyles from './BookshelfDialog.module.css';

/** Locale and time zone for checkpoint times. Both default to the viewer's own. */
export interface CheckpointTimeOptions {
  locale?: string;
  timeZone?: string;
}

type StampFormat = (unixSeconds: number, includeSeconds: boolean) => string | null;

function checkpointStampFormat({ locale, timeZone }: CheckpointTimeOptions): StampFormat {
  const build = (timeStyle: 'short' | 'medium') =>
    new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle, timeZone });
  const minutes = build('short');
  const seconds = build('medium');
  return (unixSeconds, includeSeconds) => {
    const date = new Date(unixSeconds * 1000);
    return Number.isNaN(date.getTime()) ? null : (includeSeconds ? seconds : minutes).format(date);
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
  if (!cp) return null;
  // The shelf reserves "auto" for rolling history and escapes the same user label.
  const tag = cp[2] === 'auto' ? null : cp[2] === '_auto' ? 'auto' : cp[2];
  return { unixSeconds: Number(cp[1]), tag };
}

function formatCheckpointLabel(raw: string, includeSeconds: boolean, stamp: StampFormat): string {
  const base = raw.replace(/\.quire$/i, '');
  const parsed = parseCheckpointName(base);
  const time = parsed ? stamp(parsed.unixSeconds, includeSeconds) : null;
  if (!parsed || time === null) return base;
  return parsed.tag ? `${parsed.tag} (${time})` : time;
}

/** Body of the delete confirmation. Browser Storage and checkpoint-free books omit checkpoint counts. */
export function deleteConfirmBody(
  t: Translate,
  entry: Pick<ShelfEntry, 'title' | 'checkpoints'>,
  isLocalBookshelf = true,
): string {
  if (!isLocalBookshelf) return t('bookshelf.browserDeleteConfirmBody', { title: entry.title });
  return entry.checkpoints.length > 0
    ? t('bookshelf.deleteConfirmBody', { title: entry.title, checkpoints: entry.checkpoints.length })
    : t('bookshelf.deleteConfirmBodyNoCheckpoints', { title: entry.title });
}

/** Formats checkpoint button labels with minute precision, escalating to seconds and ordinals only on collision. */
export function formatCheckpointLabels(
  checkpoints: readonly string[],
  options: CheckpointTimeOptions = {},
): string[] {
  const stamp = checkpointStampFormat(options);
  const count = (xs: string[]) => xs.reduce((m, s) => m.set(s, (m.get(s) ?? 0) + 1), new Map<string, number>());
  const minuteLabels = checkpoints.map((cp) => formatCheckpointLabel(cp, false, stamp));
  const minuteCounts = count(minuteLabels);
  const secondLabels = checkpoints.map((cp, i) =>
    (minuteCounts.get(minuteLabels[i]) ?? 0) > 1 ? formatCheckpointLabel(cp, true, stamp) : minuteLabels[i],
  );
  const secondCounts = count(secondLabels);
  const seen = new Map<string, number>();
  return secondLabels.map((label) => {
    if ((secondCounts.get(label) ?? 0) <= 1) return label;
    const n = (seen.get(label) ?? 0) + 1;
    seen.set(label, n);
    return `${label} (#${n})`;
  });
}

const wrapRow = { display: 'flex', alignItems: 'center', flexWrap: 'wrap', gap: 6 } as const;

function MoveBook({
  title, index, count, move,
}: {
  title: string;
  index: number;
  count: number;
  move: (index: number, by: -1 | 1) => boolean;
}) {
  const { t } = useI18n();
  const controls = useRef<HTMLDivElement>(null);
  const moving = useRef<-1 | 1 | null>(null);
  const shift = (by: -1 | 1) => {
    if (move(index, by)) moving.current = by;
  };
  // Follow the same book when a keyed row moves in the DOM, even across a scroll boundary.
  useLayoutEffect(() => {
    const by = moving.current;
    moving.current = null;
    if (by === null || !controls.current) return;
    controls.current.querySelectorAll('button')[by === -1 ? 0 : 1]?.focus({ preventScroll: true });
    scrollElementIntoContainer(controls.current);
  }, [index]);
  return (
    <div ref={controls} className={shelfStyles.moves}>
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronUp size={14} />}
        ariaLabel={t('combine.moveUpAria', { name: title })}
        title={t('pageDesign.moveEarlier')}
        disabled={index === 0}
        testId={`shelf-move-up-${index}`}
        onClick={() => shift(-1)}
      />
      <QButton
        variant="ghost"
        size="xs"
        icon={<ChevronDown size={14} />}
        ariaLabel={t('combine.moveDownAria', { name: title })}
        title={t('pageDesign.moveLater')}
        disabled={index === count - 1}
        testId={`shelf-move-down-${index}`}
        onClick={() => shift(1)}
      />
    </div>
  );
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
    shelfUsage,
    refreshBookshelf,
    saveToBookshelf,
    saving,
    jumpToTextDraft,
    openFromBookshelf,
    downloadFromBookshelf,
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
    shelfUsage: s.shelfUsage,
    refreshBookshelf: s.refreshBookshelf,
    saveToBookshelf: s.saveToBookshelf,
    saving: s.savingProject,
    jumpToTextDraft: s.jumpToTextDraft,
    openFromBookshelf: s.openFromBookshelf,
    downloadFromBookshelf: s.downloadFromBookshelf,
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
  const phone = usePhoneLayout();
  const isLocalBookshelf = runtime?.capabilities.bookshelf ?? false;
  const { ordered, mode, setMode, move } = useShelfOrder(bookshelf, isLocalBookshelf);
  const dirtyGuard = useDirtyGuard(
    isLocalBookshelf && labelDirty,
    () => setLabel(''),
    () => isLocalBookshelf && isLabelDirty(),
  );
  const [pendingDelete, setPendingDelete] = useState<ShelfEntry | null>(null);

  useEffect(() => {
    if (bookshelfOpen) void refreshBookshelf();
  }, [bookshelfOpen, refreshBookshelf]);

  const handleSave = async () => {
    const ok = await saveToBookshelf(undefined, isLocalBookshelf ? label.trim() || undefined : undefined);
    if (ok && isLocalBookshelf) setLabel('');
  };

  const usage = resolveShelfUsage(shelfUsage, bookshelf);

  return (
    <>
      <QDialog
        open={bookshelfOpen}
        onOpenChange={setBookshelfOpen}
        title={t(isLocalBookshelf ? 'bookshelf.title' : 'bookshelf.browserTitle')}
        wide
        testId="bookshelf-dialog"
        dirtyGuard={dirtyGuard}
        dismissDisabled={saving}
        footer={({ requestClose }) => (
          <>
            <QButton
              variant="secondary"
              size="sm"
              ariaLabel={t('bookshelf.refreshAria')}
              title={phone ? t('bookshelf.refreshAria') : undefined}
              icon={<RefreshCw size={14} />}
              onClick={() => void refreshBookshelf()}
            >
              {!phone && t('common.refresh')}
            </QButton>
            <QButton variant="secondary" size="sm" dialogDismiss disabled={saving} onClick={requestClose}>
              {t('common.close')}
            </QButton>
          </>
        )}
      >
        {({ requestGuard }) => (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
            {!isLocalBookshelf && (
              <div
                className={`${styles.banner} ${usage.atCapacity ? styles.bannerWarn : ''}`}
                data-testid="bookshelf-browser-summary"
              >
                <span style={{ flex: '1 1 220px', fontSize: 'var(--q-text-sm)' }}>
                  {t('bookshelf.browserStorageNote')}
                </span>
                <div style={wrapRow}>
                  {usage.maxEntries !== null && (
                    <QBadge tone={usage.atCapacity ? 'warn' : 'neutral'} testId="bookshelf-usage">
                      {t('bookshelf.browserUsageCount', {
                        count: formatNumber(usage.count, 0),
                        max: formatNumber(usage.maxEntries, 0),
                      })}{' '}
                      · {formatByteSize(usage.totalBytes, t, formatNumber)}
                    </QBadge>
                  )}
                  <QButton
                    variant="ghost"
                    size="xs"
                    disabled={saving}
                    testId="bookshelf-get-native"
                    onClick={() => { setBookshelfOpen(false); setRoute('download'); }}
                  >
                    {t('file.downloadNative')}
                  </QButton>
                </div>
              </div>
            )}

            {structure && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                <div className={styles.banner}>
                  {isLocalBookshelf ? (
                    <div style={{ flex: 1 }}>
                      <QInput
                        label={t('bookshelf.saveLabel')}
                        value={label}
                        readOnly={saving}
                        onChange={setLabel}
                        placeholder={t('bookshelf.savePlaceholder')}
                        testId="bookshelf-label-input"
                      />
                    </div>
                  ) : (
                    <div style={{ flex: '1 1 180px', minWidth: 0, fontSize: 'var(--q-text-sm)' }}>
                      <strong>{structure.title}</strong>
                    </div>
                  )}
                  <div style={wrapRow}>
                    {textDraftCount ? (
                      <QButton variant="primary" testId="bookshelf-review-drafts"
                        onClick={() => requestGuard(() => {
                          setBookshelfOpen(false);
                          void jumpToTextDraft();
                        })}>
                        {t('replace.reviewDrafts')}
                      </QButton>
                    ) : (
                      <QButton
                        variant="primary"
                        size="sm"
                        icon={<Save size={14} />}
                        testId="bookshelf-save-btn"
                        disabled={saving}
                        onClick={() => void handleSave()}
                      >
                        {t(isLocalBookshelf ? 'bookshelf.saveButton' : 'bookshelf.saveBrowserButton')}
                      </QButton>
                    )}
                    {!isLocalBookshelf && (
                      <QButton
                        variant="secondary"
                        size="sm"
                        icon={<Download size={14} />}
                        disabled={saving}
                        testId="bookshelf-export-archive"
                        onClick={() => void exportArchive()}
                      >
                        {t('file.exportArchive')}
                      </QButton>
                    )}
                  </div>
                </div>
                {textDraftCount > 0 && (
                  <p role="note" data-testid="bookshelf-unsaved-drafts-note" className={`${styles.optHint} ${styles.optHintWarn}`}>
                    {tp('edit.unsavedDraftsExcluded', textDraftCount)}
                  </p>
                )}
              </div>
            )}

            {bookshelf.length === 0 ? (
              <div style={{ fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-muted)' }}>
                {t(isLocalBookshelf ? 'bookshelf.empty' : 'bookshelf.browserEmpty')}
              </div>
            ) : (
              <div className={shelfStyles.list}>
                {ordered.length > 1 && (
                  <div className={shelfStyles.order}>
                    <QSegmentedControl<ShelfOrder>
                      ariaLabel={t('bookshelf.order')}
                      value={mode}
                      onChange={setMode}
                      options={[
                        { value: 'recent', label: t('bookshelf.recent'), testId: 'shelf-order-recent' },
                        { value: 'custom', label: t('bookshelf.custom'), testId: 'shelf-order-custom' },
                      ]}
                    />
                  </div>
                )}
                {ordered.map((entry, index) => {
                  const isThisTab = !isLocalBookshelf && entry.lockState === 'this_tab';
                  const lockedOther = !isLocalBookshelf && entry.lockState === 'other_tab';
                  const openLabel = isLocalBookshelf
                    ? t('bookshelf.openLatest')
                    : lockedOther
                      ? t('bookshelf.openCopy')
                      : t('common.open');
                  const compactDownload = phone && (isLocalBookshelf || lockedOther);
                  const deleteAgent = t(
                    isLocalBookshelf ? 'bookshelf.deleteConfirmAgent' : 'bookshelf.browserDeleteConfirmAgent',
                    { title: entry.title },
                  );
                  return (
                    <div key={entry.bookKey ?? entry.id} className={`${styles.blockCard} ${shelfStyles.entry}`} data-testid={`bookshelf-entry-${entry.id}`}>
                      <div className={styles.blockCardHeader}>
                        <div className={shelfStyles.book}>
                          <div className={shelfStyles.details}>
                            <div style={{ ...wrapRow, minWidth: 0 }}>
                              <QSectionHeading>{entry.title}</QSectionHeading>
                              {entry.sourceKind === 'pdf' && <QBadge tone="accent">PDF</QBadge>}
                              {isLocalBookshelf && <QBadge tone="neutral">{entry.id}</QBadge>}
                              {isThisTab && (
                                <QBadge tone="accent" testId={`bookshelf-this-tab-${entry.id}`}>
                                  {t('bookshelf.thisTab')}
                                </QBadge>
                              )}
                              {lockedOther && (
                                <QBadge tone="warn" testId={`bookshelf-other-tab-${entry.id}`}>
                                  {t('bookshelf.openInAnotherTab')}
                                </QBadge>
                              )}
                            </div>
                            <div className={shelfStyles.meta}>
                              {isLocalBookshelf && (
                                <>
                                  {entry.authors?.join(', ') || t('bookshelf.unknownAuthor')} ·{' '}
                                  {entry.sourceKind === 'pdf'
                                    ? t('bookshelf.pdfPages', { pages: formatNumber(entry.pageCount ?? 0, 0) })
                                    : t('bookshelf.epubSummary', {
                                        volumes: entry.volumeCount ?? 0,
                                        words: formatNumber(entry.totalWords ?? 0, 0),
                                      })}{' '}
                                  ·{' '}
                                </>
                              )}
                              <span data-testid={`bookshelf-size-${entry.id}`}>
                                {formatByteSize(entry.sizeBytes, t, formatNumber)}
                              </span>{' '}
                              · {formatDate(entry.savedAtUnix)}
                            </div>
                          </div>
                          {mode === 'custom' && ordered.length > 1 && (
                            <MoveBook title={entry.title} index={index} count={ordered.length} move={move} />
                          )}
                        </div>
                        <div className={shelfStyles.actions}>
                          <QButton
                            variant="secondary"
                            size="xs"
                            icon={lockedOther ? <Copy size={13} /> : <FolderOpen size={13} />}
                            testId={`bookshelf-open-${entry.id}`}
                            disabled={saving || isThisTab}
                            title={isThisTab ? t('bookshelf.alreadyOpenThisTab') : undefined}
                            onClick={() =>
                              requestGuard(() => void openFromBookshelf(entry.id, { asCopy: lockedOther, bookKey: entry.bookKey }))
                            }
                          >
                            {openLabel}
                          </QButton>
                          <QButton
                            variant="secondary"
                            size="xs"
                            icon={<Download size={13} />}
                            disabled={saving}
                            testId={`bookshelf-download-${entry.id}`}
                            ariaLabel={t('bookshelf.downloadQuire')}
                            title={compactDownload ? t('bookshelf.downloadQuire') : undefined}
                            onClick={() => void downloadFromBookshelf(entry.id, entry.bookKey)}
                          >
                            {!compactDownload && t('bookshelf.downloadQuire')}
                          </QButton>
                          {/* Ghost: Save is this view's one filled button; carmine is the confirmation's. */}
                          <QButton
                            variant="ghost"
                            size="xs"
                            icon={<Trash2 size={13} />}
                            testId={`bookshelf-delete-${entry.id}`}
                            disabled={saving || lockedOther}
                            ariaLabel={t('common.delete')}
                            title={lockedOther ? t('bookshelf.deleteDisabledOtherTab') : phone ? t('common.delete') : undefined}
                            agentConfirm={deleteAgent}
                            onClick={() => setPendingDelete(entry)}
                          >
                            {!phone && t('common.delete')}
                          </QButton>
                        </div>
                      </div>

                      {entry.checkpoints.length > 0 && (() => {
                        const labels = formatCheckpointLabels(entry.checkpoints, { locale });
                        return (
                          <div className={styles.formRow}>
                            <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)', display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                              <History size={12} /> {t('common.colonLabel', { a: t('bookshelf.checkpoints') })}
                            </span>
                            {entry.checkpoints.map((cp, idx) => (
                              <QButton
                                key={cp}
                                variant="ghost"
                                size="xs"
                                disabled={saving}
                                title={cp}
                                onClick={() => requestGuard(() => void openFromBookshelf(entry.id, { checkpoint: cp, bookKey: entry.bookKey }))}
                              >
                                {t('common.colonPair', { a: t('bookshelf.restoreCheckpoint'), b: labels[idx] })}
                              </QButton>
                            ))}
                          </div>
                        );
                      })()}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </QDialog>

      <QDialog
        open={Boolean(pendingDelete)}
        onOpenChange={(open) => { if (!open) setPendingDelete(null); }}
        title={t(isLocalBookshelf ? 'bookshelf.deleteConfirmTitle' : 'bookshelf.browserDeleteConfirmTitle')}
        size="sm"
        confirm
        testId="bookshelf-delete-confirm"
        footer={pendingDelete && (
          <>
            <QButton variant="secondary" size="sm" dialogDismiss onClick={() => setPendingDelete(null)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="danger"
              size="sm"
              testId="confirm-delete-bookshelf"
              onClick={() => {
                const target = pendingDelete;
                setPendingDelete(null);
                void deleteFromBookshelf(target.id, target.bookKey);
              }}
            >
              {t('common.delete')}
            </QButton>
          </>
        )}
      >
        {pendingDelete && (
          <p className={styles.preflightLead}>{deleteConfirmBody(t, pendingDelete, isLocalBookshelf)}</p>
        )}
      </QDialog>
    </>
  );
}
