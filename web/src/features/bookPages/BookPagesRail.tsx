import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  AddedPage,
  AddedPageKind,
  AddedPagePosition,
  BookPageEntry,
  ContractBounds,
  ImageDiagnostic,
  TypographyPreviewReport,
} from '@/client/types';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { type MessageKey, useI18n } from '@/i18n';
import { type PageDesignTarget, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QSelect, type QSelectOption, QSheet, useSingleFlightDryRun } from '@/ui';
import { ChevronDown, ExternalLink, StackedPages } from '@/ui/icons';
import {
  ADDED_KIND_LABEL_KEYS,
  ADDED_KIND_TIP_KEYS,
  ADDED_PAGE_KINDS,
  buildAddedPagePositionOptions,
  defaultPositionForTarget,
  generateAddedPageId,
  keyToRailId,
  makeNewAddedPage,
  MAX_RAIL_ROWS_INITIAL,
  optionValueToPosition,
  positionToOptionValue,
  railEntryToTarget,
  targetToRailId,
} from './bookPagesModel';
import styles from './BookPages.module.css';

const NODE_KIND_KEYS: Record<string, MessageKey> = {
  front_matter: 'structure.kind.front_matter',
  part: 'structure.kind.part',
  volume: 'structure.kind.volume',
  book: 'structure.kind.book',
  chapter: 'structure.kind.chapter',
  back_matter: 'structure.kind.back_matter',
};

function PageThumbGlyph({
  kind,
  subkind,
  enabled,
  artworkAssetId,
  bookImageIds,
  fit,
}: {
  kind: BookPageEntry['key']['kind'];
  subkind?: string | null;
  enabled: boolean;
  artworkAssetId: string | null;
  bookImageIds: ReadonlySet<string>;
  fit?: string;
}) {
  const category =
    artworkAssetId && !bookImageIds.has(artworkAssetId) ? ('pages' as const) : undefined;
  const thumbUrl = useAssetObjectUrl(artworkAssetId, category);

  return (
    <span className={`${styles.thumbGlyph} ${!enabled ? styles.thumbGlyphOff : ''}`} aria-hidden="true">
      {thumbUrl ? (
        <img
          src={thumbUrl}
          alt=""
          className={styles.thumbGlyphImg}
          style={{ objectFit: fit === 'cover' ? 'cover' : 'contain' }}
        />
      ) : kind === 'title_page' ? (
        <span className={styles.glyphTitle}>
          <span style={{ width: 18 }} />
          <span style={{ width: 12 }} />
          <span style={{ width: 10, marginTop: 3 }} />
        </span>
      ) : kind === 'divider_page' ? (
        <span className={styles.glyphCenter}>
          <span style={{ width: 16 }} />
          <i style={{ width: 10 }} />
        </span>
      ) : kind === 'end_page' ? (
        <span className={styles.glyphCenter}>
          <span style={{ width: 14 }} />
          <i style={{ width: 8 }} />
        </span>
      ) : subkind === 'half_title' ? (
        <span className={styles.glyphUpper}>
          <span style={{ width: 14 }} />
        </span>
      ) : subkind === 'dedication' ? (
        <span className={styles.glyphUpper}>
          <span style={{ width: 12 }} />
          <span style={{ width: 8 }} />
        </span>
      ) : subkind === 'epigraph' ? (
        <span className={styles.glyphRight}>
          <span style={{ width: 14 }} />
          <span style={{ width: 12 }} />
          <span style={{ width: 7 }} />
        </span>
      ) : subkind === 'credits' ? (
        <span className={styles.glyphFoot}>
          <span style={{ width: 16 }} />
          <span style={{ width: 16 }} />
          <span style={{ width: 10 }} />
        </span>
      ) : null}
    </span>
  );
}

export interface BookPagesRailProps {
  bookPages: readonly BookPageEntry[];
  addedPages: readonly AddedPage[];
  artworkDiagnostics: readonly ImageDiagnostic[];
  bookImageIds: ReadonlySet<string>;
  layoutAssets: {
    title: { assetId: string | null; fit: string };
    dividers: Record<string, { assetId: string | null; fit: string }>;
    end: { assetId: string | null; fit: string };
    added: Record<string, { assetId: string | null; fit: string }>;
  };
  bounds: ContractBounds;
  activeTarget: PageDesignTarget;
  addPopoverOpen: boolean;
  onAddPopoverOpenChange: (open: boolean) => void;
  onSelectTarget: (target: PageDesignTarget) => void;
  onOpenBookOptions: () => void;
  onAddPage: (page: AddedPage) => Promise<void>;
  /** Portrait phone layout: renders 44px picker trigger + Add button, mounting rail & Add UI in QSheets. */
  phoneMode?: boolean;
  /** Active page display title shown on the phone picker trigger button. */
  activeTitle?: string;
}

/**
 * Book Pages left rail (`bookpages/spec.md` §§2.4, 2.8):
 * Lists `VolumeSettingsView.book_pages` in physical book order with plain front/back blank rows,
 * read-only Contents row linking to Book Options, inactive/continued indicator, chapter gaps,
 * and the Add Page popover with single-flight dry-run impact preview.
 */
export function BookPagesRail({
  bookPages,
  addedPages,
  artworkDiagnostics,
  bookImageIds,
  layoutAssets,
  bounds,
  activeTarget,
  addPopoverOpen,
  onAddPopoverOpenChange,
  onSelectTarget,
  onOpenBookOptions,
  onAddPage,
  phoneMode = false,
  activeTitle,
}: BookPagesRailProps) {
  const { t, tp } = useI18n();
  const { client, activeVolumeId, projectGen } = useStudioShallow((s) => ({
    client: s.client,
    activeVolumeId: s.activeVolumeId,
    projectGen: s.projectGen,
  }));

  const [showAllRows, setShowAllRows] = useState(false);
  const [phonePickerOpen, setPhonePickerOpen] = useState(false);
  const [draftKind, setDraftKind] = useState<AddedPageKind>('dedication');
  const [draftPos, setDraftPos] = useState<AddedPagePosition>({ slot: 'after_title' });
  const [adding, setAdding] = useState(false);
  const addBtnRef = useRef<HTMLDivElement | null>(null);
  const firstOptionRef = useRef<HTMLButtonElement | null>(null);
  const restoreFocusRef = useRef(false);

  const maxAddedPages = bounds.page_design.max_added_pages;
  const atAddLimit = addedPages.length >= maxAddedPages;

  const [prevAddOpen, setPrevAddOpen] = useState(false);
  if (addPopoverOpen !== prevAddOpen) {
    setPrevAddOpen(addPopoverOpen);
    if (addPopoverOpen) {
      setDraftKind('dedication');
      setDraftPos(defaultPositionForTarget(activeTarget, addedPages));
    }
  }

  const closePopover = useCallback(
    (restoreFocus: boolean) => {
      restoreFocusRef.current = restoreFocus;
      onAddPopoverOpenChange(false);
    },
    [onAddPopoverOpenChange],
  );

  // Move focus into the first option when opening, and return focus to the Add button on close.
  useEffect(() => {
    if (addPopoverOpen) {
      const frame = window.requestAnimationFrame(() => {
        firstOptionRef.current?.focus();
      });
      return () => window.cancelAnimationFrame(frame);
    }
    if (restoreFocusRef.current) {
      restoreFocusRef.current = false;
      const trigger = addBtnRef.current?.querySelector<HTMLButtonElement>(
        '[data-testid="book-pages-add-btn"]',
      );
      trigger?.focus();
    }
  }, [addPopoverOpen]);

  // Close the Add-page popover on outside pointer presses (desktop popover only; phone uses QSheet).
  useEffect(() => {
    if (!addPopoverOpen || phoneMode) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target;
      if (!(target instanceof Node)) return;
      if (addBtnRef.current?.contains(target)) return;
      if (
        target instanceof Element &&
        target.closest('[data-q-slot="select-content"], [role="listbox"], [role="option"]')
      ) {
        return;
      }
      closePopover(false);
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  }, [addPopoverOpen, phoneMode, closePopover]);

  // Single-flight dry run for the Add popover impact line (BP-6)
  const dryRun = useSingleFlightDryRun<AddedPage[], TypographyPreviewReport | null>({
    generation: projectGen,
    execute: async (nextAddedPages) => {
      if (!client) return null;
      return client.previewTypographyImpact(activeVolumeId, { added_pages: nextAddedPages });
    },
  });

  useEffect(() => {
    if (!addPopoverOpen) {
      dryRun.cancel();
      return;
    }
    const id = generateAddedPageId(draftKind, addedPages);
    const candidate = makeNewAddedPage({
      id,
      kind: draftKind,
      name: t(ADDED_KIND_LABEL_KEYS[draftKind]),
      position: draftPos,
    });
    dryRun.run([...addedPages, candidate]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [addPopoverOpen, draftKind, draftPos, addedPages, activeVolumeId]);

  // Build legal position options (book-boundary positions; cap Sections group at 100 dividers)
  const positionOptions = useMemo<QSelectOption<string>[]>(
    () => buildAddedPagePositionOptions({ bookPages, activeTarget, t }),
    [bookPages, activeTarget, t],
  );

  const activeRailId = targetToRailId(activeTarget);
  const visibleRows =
    !showAllRows && bookPages.length > MAX_RAIL_ROWS_INITIAL
      ? bookPages.slice(0, MAX_RAIL_ROWS_INITIAL)
      : bookPages;
  const hiddenRowCount = bookPages.length - visibleRows.length;

  const findArtworkDiag = useCallback(
    (entry: BookPageEntry): ImageDiagnostic | null => {
      if (entry.key.kind === 'title_page') {
        return artworkDiagnostics.find((d) => d.role === 'title_page') ?? null;
      }
      if (entry.key.kind === 'divider_page') {
        const nid = entry.key.node_id;
        return artworkDiagnostics.find((d) => d.role === 'divider_page' && d.node_id === nid) ?? null;
      }
      if (entry.key.kind === 'end_page') {
        return artworkDiagnostics.find((d) => d.role === 'end_page') ?? null;
      }
      if (entry.key.kind === 'added_page') {
        const aid = entry.key.id;
        return artworkDiagnostics.find((d) => d.role === 'added_page' && d.added_page_id === aid) ?? null;
      }
      return null;
    },
    [artworkDiagnostics],
  );

  const artworkForEntry = (entry: BookPageEntry): { assetId: string | null; fit: string } => {
    if (entry.key.kind === 'title_page') return layoutAssets.title;
    if (entry.key.kind === 'divider_page') {
      return layoutAssets.dividers[String(entry.key.node_id)] ?? { assetId: null, fit: 'contain' };
    }
    if (entry.key.kind === 'end_page') return layoutAssets.end;
    if (entry.key.kind === 'added_page') {
      return layoutAssets.added[entry.key.id] ?? { assetId: null, fit: 'contain' };
    }
    return { assetId: null, fit: 'contain' };
  };

  const insertionAfterRowIndex = useMemo(() => {
    if (!addPopoverOpen) return -1;
    if (draftPos.slot === 'before_title') {
      const idx = visibleRows.findIndex((r) => r.key.kind === 'title_page');
      return idx > 0 ? idx - 1 : 0;
    }
    if (draftPos.slot === 'after_title') {
      return visibleRows.findIndex((r) => r.key.kind === 'title_page');
    }
    if (draftPos.slot === 'before_contents') {
      const idx = visibleRows.findIndex((r) => r.key.kind === 'contents_page');
      return idx > 0 ? idx - 1 : visibleRows.findIndex((r) => r.key.kind === 'title_page');
    }
    if (draftPos.slot === 'after_contents') {
      return visibleRows.findIndex((r) => r.key.kind === 'contents_page');
    }
    if (draftPos.slot === 'after_divider') {
      return visibleRows.findIndex(
        (r) => r.key.kind === 'divider_page' && r.key.node_id === draftPos.node_id,
      );
    }
    if (draftPos.slot === 'before_end') {
      const idx = visibleRows.findIndex((r) => r.key.kind === 'end_page');
      return idx > 0 ? idx - 1 : visibleRows.length - 1;
    }
    return -1;
  }, [addPopoverOpen, draftPos, visibleRows]);

  const handleConfirmAdd = async () => {
    if (adding || atAddLimit) return;
    setAdding(true);
    try {
      const id = generateAddedPageId(draftKind, addedPages);
      const page = makeNewAddedPage({
        id,
        kind: draftKind,
        name: t(ADDED_KIND_LABEL_KEYS[draftKind]),
        position: draftPos,
      });
      await onAddPage(page);
      closePopover(false);
    } finally {
      setAdding(false);
    }
  };

  const impact = dryRun.data;
  const formatDelta = (n: number) => (n > 0 ? `+${n}` : String(n));

  const addPageFormContent = (
    <>
      <div
        className={styles.addKindList}
        role="listbox"
        aria-label={t('pageDesign.kind')}
      >
        {ADDED_PAGE_KINDS.map((kind, idx) => {
          const selected = draftKind === kind;
          return (
            <button
              key={kind}
              ref={idx === 0 ? firstOptionRef : undefined}
              type="button"
              role="option"
              aria-selected={selected}
              className={`${styles.addKindOption} ${selected ? styles.addKindOptionSelected : ''}`}
              data-q-tip={t(ADDED_KIND_TIP_KEYS[kind])}
              data-testid={`book-pages-add-kind-${kind}`}
              onClick={() => setDraftKind(kind)}
            >
              <span className={styles.addKindMiniGlyph} aria-hidden="true" />
              <span className={styles.addKindLabel}>{t(ADDED_KIND_LABEL_KEYS[kind])}</span>
            </button>
          );
        })}
      </div>

      <QSelect<string>
        label={t('common.position')}
        value={positionToOptionValue(draftPos)}
        options={positionOptions}
        testId="book-pages-add-position"
        onChange={(val) => setDraftPos(optionValueToPosition(val))}
      />

      <div
        className={styles.addImpactLine}
        aria-busy={dryRun.pending ? true : undefined}
        data-testid="book-pages-add-impact"
      >
        {impact ? (
          <span>
            {t('pageDesign.addImpact', {
              pages: t('status.pages', { pages: formatDelta(impact.delta_pages) }),
              sheets: tp('status.sheets', Math.abs(impact.delta_sheets), {
                count: formatDelta(impact.delta_sheets),
              }),
              blanks: tp('status.blanks', impact.after_blanks),
            })}
          </span>
        ) : (
          <span>{'\u00a0'}</span>
        )}
      </div>

      <div className={styles.addPopoverActions}>
        <QButton
          variant="ghost"
          size="sm"
          onClick={() => closePopover(true)}
        >
          {t('common.cancel')}
        </QButton>
        <QButton
          variant="primary"
          size="sm"
          busy={adding}
          disabled={atAddLimit}
          testId="book-pages-add-confirm"
          onClick={() => void handleConfirmAdd()}
        >
          {t('common.add')}
        </QButton>
      </div>
    </>
  );

  const railListEl = (
    <div
      className={styles.railList}
      role="listbox"
      aria-label={t('pageDesign.dialogTitle')}
      data-testid="book-pages-rail-list"
    >
      {visibleRows.map((entry, idx) => {
        const rowId = keyToRailId(entry.key);
        const showInsertAfter = insertionAfterRowIndex === idx;

        // Plain front/back blank count rows (non-selectable, non-focusable)
        if (entry.key.kind === 'front_blanks' || entry.key.kind === 'trailing_blanks') {
          const blanks = entry.blank_pages ?? 0;
          const flyleaves = entry.flyleaves ?? 0;
          const label =
            flyleaves > 0
              ? `${tp('status.blanks', blanks)} · ${tp('status.flyleaves', flyleaves)}`
              : tp('status.blanks', blanks);
          return (
            <div key={rowId} className={styles.railEntryWrap}>
              <div className={styles.blankCountRow} data-testid={`book-pages-row-${rowId}`}>
                <span className={styles.fixedPaperMark} aria-hidden="true" />
                <span className={styles.blankCountText}>{label}</span>
              </div>
              {showInsertAfter && <div className={styles.insertMark} aria-hidden="true" />}
            </div>
          );
        }

        // Read-only Contents row with external link to Book Options
        if (entry.key.kind === 'contents_page') {
          const pageLabel =
            entry.enabled && entry.page != null
              ? `${entry.exact ? '' : '~'}${t('canvas.pageNum', { page: entry.page })}`
              : null;
          const rowTip = `${t('typeset.toc')}${pageLabel ? ` · ${pageLabel}` : ''}. ${t('pageDesign.contentsRowTip')}`;
          return (
            <div key={rowId} className={styles.railEntryWrap}>
              <div
                className={styles.contentsRow}
                tabIndex={0}
                data-q-tip={rowTip}
                data-testid="book-pages-row-contents"
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    setPhonePickerOpen(false);
                    onOpenBookOptions();
                  }
                }}
              >
                <span className={styles.fixedPaperMark} aria-hidden="true" />
                <span className={styles.contentsTitle}>{t('typeset.toc')}</span>
                {pageLabel ? (
                  <span className={`${styles.contentsPage} q-mono`}>{pageLabel}</span>
                ) : (
                  <QBadge tone="neutral">{t('pageDesign.off')}</QBadge>
                )}
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<ExternalLink size={12} />}
                  ariaLabel={t('typeset.bookOptions')}
                  title={t('typeset.bookOptions')}
                  testId="book-pages-open-book-options"
                  onClick={() => {
                    setPhonePickerOpen(false);
                    onOpenBookOptions();
                  }}
                />
              </div>
              {entry.chapters_after > 0 && (
                <div className={styles.chapterGap} aria-hidden="true">
                  <span>{tp('pane.chaptersCount', entry.chapters_after)}</span>
                </div>
              )}
              {showInsertAfter && <div className={styles.insertMark} aria-hidden="true" />}
            </div>
          );
        }

        // Selectable page card (title, divider, added, end)
        const selected = rowId === activeRailId;
        const diag = findArtworkDiag(entry);
        const art = artworkForEntry(entry);
        const pageNum =
          entry.enabled && entry.page != null
            ? `${entry.exact ? '' : '~'}${t('canvas.pageNum', { page: entry.page })}`
            : null;

        let kindPrefix: string | null = null;
        if (entry.key.kind === 'divider_page' && entry.subkind && NODE_KIND_KEYS[entry.subkind]) {
          kindPrefix = t(NODE_KIND_KEYS[entry.subkind]);
        } else if (
          entry.key.kind === 'added_page' &&
          entry.subkind &&
          entry.subkind in ADDED_KIND_LABEL_KEYS
        ) {
          kindPrefix = t(ADDED_KIND_LABEL_KEYS[entry.subkind as AddedPageKind]);
        }

        const titleText =
          entry.key.kind === 'title_page'
            ? t('pageDesign.slotTitle')
            : entry.key.kind === 'end_page'
              ? t('pageDesign.slotEnd')
              : entry.title;

        const inactiveLabel =
          entry.inactive_reason === 'divider_continued'
            ? t('pageDesign.inactiveContinued')
            : entry.inactive_reason === 'divider_not_in_volume'
              ? t('pageDesign.inactiveMissingDivider')
              : null;

        const indent = entry.level >= 2;
        return (
          <div key={rowId} className={styles.railEntryWrap}>
            <button
              type="button"
              role="option"
              aria-selected={selected}
              aria-label={
                entry.key.kind === 'divider_page'
                  ? t('pageDesign.slotDivider', { title: entry.title })
                  : undefined
              }
              className={`${styles.pageCard} ${selected ? styles.pageCardSelected : ''} ${
                indent ? styles.pageCardIndented : ''
              }`}
              data-testid={`book-pages-card-${rowId}`}
              onClick={() => {
                const next = railEntryToTarget(entry, activeTarget.returnToBookOptions);
                if (next) {
                  setPhonePickerOpen(false);
                  onSelectTarget(next);
                }
              }}
            >
              <PageThumbGlyph
                kind={entry.key.kind}
                subkind={entry.subkind}
                enabled={entry.enabled && !entry.inactive_reason}
                artworkAssetId={art.assetId}
                bookImageIds={bookImageIds}
                fit={art.fit}
              />
              <span className={styles.pageCardBody}>
                <span className={styles.pageCardTitle}>{titleText}</span>
                <span className={styles.pageCardMeta}>
                  {inactiveLabel ? (
                    <QBadge tone="warn">{inactiveLabel}</QBadge>
                  ) : !entry.enabled ? (
                    <QBadge tone="neutral">{t('pageDesign.off')}</QBadge>
                  ) : (
                    <>
                      <span className="q-mono">
                        {kindPrefix && pageNum
                          ? `${kindPrefix} · ${pageNum}`
                          : pageNum ?? kindPrefix ?? ''}
                      </span>
                      {diag && diag.severity !== 'ok' && diag.effective_dpi != null && (
                        <QBadge tone={diag.severity === 'critical' ? 'danger' : 'warn'}>
                          {t('images.dpiValue', { dpi: Math.floor(diag.effective_dpi) })}
                        </QBadge>
                      )}
                    </>
                  )}
                </span>
              </span>
            </button>
            {entry.chapters_after > 0 && (
              <div className={styles.chapterGap} aria-hidden="true">
                <span>{tp('pane.chaptersCount', entry.chapters_after)}</span>
              </div>
            )}
            {showInsertAfter && <div className={styles.insertMark} aria-hidden="true" />}
          </div>
        );
      })}

      {hiddenRowCount > 0 && (
        <QButton
          variant="ghost"
          size="xs"
          className={styles.morePagesBtn}
          onClick={() => setShowAllRows(true)}
        >
          {t('pageDesign.morePages', { count: hiddenRowCount })}
        </QButton>
      )}
    </div>
  );

  if (phoneMode) {
    return (
      <>
        <div className={styles.phonePickerBar} data-testid="book-pages-phone-bar">
          <button
            type="button"
            className={styles.phonePickerTrigger}
            data-testid="book-pages-phone-picker-trigger"
            onClick={() => setPhonePickerOpen(true)}
          >
            <span className={styles.phonePickerTitle}>
              {activeTitle || t('pageDesign.slotTitle')}
            </span>
            <ChevronDown size={15} aria-hidden="true" />
          </button>
          <div ref={addBtnRef}>
            <QButton
              variant="secondary"
              size="sm"
              icon={<StackedPages size={13} />}
              disabled={atAddLimit}
              title={
                atAddLimit
                  ? t('pageDesign.addLimitTip', { max: maxAddedPages })
                  : t('pageDesign.addPageTip')
              }
              testId="book-pages-add-btn"
              onClick={() => onAddPopoverOpenChange(true)}
            >
              {t('pageDesign.addPage')}
            </QButton>
          </div>
        </div>

        <QSheet
          open={phonePickerOpen}
          size="full"
          layer="modal"
          onOpenChange={setPhonePickerOpen}
          title={t('pageDesign.dialogTitle')}
          testId="book-pages-picker-sheet"
          bodyScrollable={false}
        >
          {railListEl}
        </QSheet>

        <QSheet
          open={addPopoverOpen}
          size="auto"
          layer="modal"
          onOpenChange={(open) => {
            if (!open) closePopover(true);
          }}
          title={t('pageDesign.addPage')}
          testId="book-pages-add-popover"
        >
          <div className={styles.phoneAddSheetBody}>{addPageFormContent}</div>
        </QSheet>
      </>
    );
  }

  return (
    <aside className={styles.rail} aria-label={t('pageDesign.dialogTitle')}>
      <div
        ref={addBtnRef}
        className={styles.railAddWrap}
        onKeyDown={(e) => {
          if (addPopoverOpen && e.key === 'Escape' && !e.defaultPrevented) {
            e.preventDefault();
            e.stopPropagation();
            e.nativeEvent.stopImmediatePropagation();
            closePopover(true);
          }
        }}
      >
        <QButton
          variant="secondary"
          size="xs"
          icon={<StackedPages size={12} />}
          disabled={atAddLimit}
          title={
            atAddLimit
              ? t('pageDesign.addLimitTip', { max: maxAddedPages })
              : t('pageDesign.addPageTip')
          }
          testId="book-pages-add-btn"
          className={styles.railAddBtn}
          onClick={() => {
            if (addPopoverOpen) closePopover(true);
            else onAddPopoverOpenChange(true);
          }}
        >
          {t('pageDesign.addPage')}
        </QButton>

        {/* Add single-page binder insert popover beside the rail */}
        {addPopoverOpen && (
          <div
            className={styles.addPopover}
            role="dialog"
            aria-label={t('pageDesign.addPage')}
            data-testid="book-pages-add-popover"
          >
            {addPageFormContent}
          </div>
        )}
      </div>

      {/* Physical book sequence list */}
      {railListEl}
    </aside>
  );
}
