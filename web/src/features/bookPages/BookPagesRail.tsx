import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type {
  AddedPage,
  AddedPageKind,
  AddedPagePosition,
  BookPageEntry,
  ImageDiagnostic,
  TypographyPreviewReport,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudioShallow } from '@/state/studioStore';
import {
  type OptionsSubjectItem,
  QBadge,
  QButton,
  QSelect,
  type QSelectOption,
  QSheet,
  useSingleFlightDryRun,
} from '@/ui';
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

export interface UseBookPagesRailParams {
  bookPages: readonly BookPageEntry[];
  addedPages: readonly AddedPage[];
  artworkDiagnostics: readonly ImageDiagnostic[];
  maxAddedPages: number;
  activeTarget: PageDesignTarget;
  activeTitle: string;
  addPopoverOpen: boolean;
  onAddPopoverOpenChange: (open: boolean) => void;
  onOpenPicker: () => void;
  onSelectTarget: (target: PageDesignTarget) => void;
  onOpenBookOptions: () => void;
  onAddPage: (page: AddedPage) => Promise<boolean>;
  isPhone: boolean;
}

export interface BookPagesRailParts {
  items: OptionsSubjectItem[];
  top: React.ReactNode;
  bottom: React.ReactNode;
  float: React.ReactNode;
  phoneRail: React.ReactNode;
  closeAddPopover: (restoreFocus: boolean) => void;
}

/**
 * Builds the `QOptionsDialog` subjects rail parts, Add Page popover/sheet with single-flight
 * impact preview, and portrait phone picker sheet for Book Pages.
 */
export function useBookPagesRail({
  bookPages,
  addedPages,
  artworkDiagnostics,
  maxAddedPages,
  activeTarget,
  activeTitle,
  addPopoverOpen,
  onAddPopoverOpenChange,
  onOpenPicker,
  onSelectTarget,
  onOpenBookOptions,
  onAddPage,
  isPhone,
}: UseBookPagesRailParams): BookPagesRailParts {
  const { t, tp } = useI18n();
  const sheetListUid = useId();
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
  const addTriggerWrapRef = useRef<HTMLDivElement | null>(null);
  const addPopoverRef = useRef<HTMLDivElement | null>(null);
  const firstOptionRef = useRef<HTMLButtonElement | null>(null);
  const restoreFocusRef = useRef(false);

  const atAddLimit = addedPages.length >= maxAddedPages;

  const [prevAddOpen, setPrevAddOpen] = useState(false);
  if (addPopoverOpen !== prevAddOpen) {
    setPrevAddOpen(addPopoverOpen);
    if (addPopoverOpen) {
      setDraftKind('dedication');
      setDraftPos(defaultPositionForTarget(activeTarget, addedPages));
    }
  }

  const closeAddPopover = useCallback(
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
      const trigger = addTriggerWrapRef.current?.querySelector<HTMLButtonElement>(
        '[data-testid="book-pages-add-btn"]',
      );
      trigger?.focus();
    }
  }, [addPopoverOpen]);

  // Close the desktop Add-page popover on outside pointer presses (phone uses QSheet).
  useEffect(() => {
    if (!addPopoverOpen || isPhone) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target;
      if (!(target instanceof Node)) return;
      if (addTriggerWrapRef.current?.contains(target)) return;
      if (addPopoverRef.current?.contains(target)) return;
      if (
        target instanceof Element &&
        target.closest('[data-q-slot="select-content"], [role="listbox"], [role="option"]')
      ) {
        return;
      }
      closeAddPopover(false);
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  }, [addPopoverOpen, isPhone, closeAddPopover]);

  // Single-flight dry run for the Add popover impact line
  const dryRun = useSingleFlightDryRun<AddedPage[], TypographyPreviewReport | null>({
    generation: projectGen,
    execute: async (nextAddedPages) => {
      if (!client) return null;
      return client.previewTypographyImpact(activeVolumeId, { added_pages: nextAddedPages });
    },
  });

  useEffect(() => {
    if (!addPopoverOpen) {
      dryRun.reset();
      return;
    }
    if (adding) {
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
  }, [addPopoverOpen, adding, draftKind, draftPos, addedPages, activeVolumeId]);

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
        return (
          artworkDiagnostics.find((d) => d.role === 'divider_page' && d.node_id === nid) ?? null
        );
      }
      if (entry.key.kind === 'end_page') {
        return artworkDiagnostics.find((d) => d.role === 'end_page') ?? null;
      }
      if (entry.key.kind === 'added_page') {
        const aid = entry.key.id;
        return (
          artworkDiagnostics.find((d) => d.role === 'added_page' && d.added_page_id === aid) ?? null
        );
      }
      return null;
    },
    [artworkDiagnostics],
  );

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
      if (await onAddPage(page)) closeAddPopover(false);
    } finally {
      setAdding(false);
    }
  };

  const impact = dryRun.error == null ? dryRun.data : null;
  const formatDelta = (n: number) => (n > 0 ? `+${n}` : String(n));

  const addPageFormContent = (
    <>
      <div className={styles.addKindList} role="listbox" aria-label={t('pageDesign.kind')}>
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
        userText
        testId="book-pages-add-position"
        onChange={(val) => setDraftPos(optionValueToPosition(val))}
      />

      <div
        className={styles.addImpactLine}
        aria-busy={dryRun.pending ? true : undefined}
        data-testid="book-pages-add-impact"
      >
        {dryRun.error != null && !dryRun.pending ? (
          <span role="alert">{humanizeError(dryRun.error, t).message}</span>
        ) : impact ? (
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
        <QButton variant="ghost" size="sm" onClick={() => closeAddPopover(true)}>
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

  const items: OptionsSubjectItem[] = visibleRows.map((entry, idx) => {
    const rowId = keyToRailId(entry.key);
    const showInsertAfter = insertionAfterRowIndex === idx;

    if (entry.key.kind === 'front_blanks' || entry.key.kind === 'trailing_blanks') {
      const blanks = entry.blank_pages ?? 0;
      const flyleaves = entry.flyleaves ?? 0;
      const label =
        flyleaves > 0
          ? `${tp('status.blanks', blanks)} · ${tp('status.flyleaves', flyleaves)}`
          : tp('status.blanks', blanks);
      return {
        id: rowId,
        customRow: (
          <div className={styles.railEntryWrap}>
            <div className={styles.blankCountRow} data-testid={`book-pages-row-${rowId}`}>
              <span className={styles.fixedPaperMark} aria-hidden="true" />
              <span className={styles.blankCountText}>{label}</span>
            </div>
            {showInsertAfter && <div className={styles.insertMark} aria-hidden="true" />}
          </div>
        ),
      };
    }

    if (entry.key.kind === 'contents_page') {
      const pageLabel =
        entry.enabled && entry.page != null
          ? `${entry.exact ? '' : '~'}${t('canvas.pageNum', { page: entry.page })}`
          : null;
      const rowTip = `${t('typeset.toc')}${pageLabel ? ` · ${pageLabel}` : ''}. ${t('pageDesign.contentsRowTip')}`;
      return {
        id: rowId,
        customRow: (
          <div className={styles.railEntryWrap}>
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
        ),
      };
    }

    const diag = findArtworkDiag(entry);
    const pageNum =
      entry.enabled && entry.page != null
        ? `${entry.exact ? '' : '~'}${t('canvas.pageNum', { page: entry.page })}`
        : null;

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

    const meta = inactiveLabel ? (
      <QBadge tone="warn">{inactiveLabel}</QBadge>
    ) : !entry.enabled ? (
      <QBadge tone="neutral">{t('pageDesign.off')}</QBadge>
    ) : (
      <>
        {pageNum && <span className="q-mono">{pageNum}</span>}
        {diag && diag.severity !== 'ok' && diag.effective_dpi != null && (
          <QBadge tone={diag.severity === 'critical' ? 'danger' : 'warn'}>
            {t('images.dpiValue', { dpi: Math.floor(diag.effective_dpi) })}
          </QBadge>
        )}
      </>
    );

    const hasAfter = entry.chapters_after > 0 || showInsertAfter;
    const afterRow = hasAfter ? (
      <>
        {entry.chapters_after > 0 && (
          <div className={styles.chapterGap} aria-hidden="true">
            <span>{tp('pane.chaptersCount', entry.chapters_after)}</span>
          </div>
        )}
        {showInsertAfter && <div className={styles.insertMark} aria-hidden="true" />}
      </>
    ) : undefined;

    return {
      id: rowId,
      label: titleText,
      ariaLabel:
        entry.key.kind === 'divider_page'
          ? t('pageDesign.slotDivider', { title: entry.title })
          : undefined,
      meta,
      off: !entry.enabled || Boolean(entry.inactive_reason),
      indented: entry.level >= 2,
      testId: `book-pages-card-${rowId}`,
      afterRow,
    };
  });

  const morePagesButton =
    hiddenRowCount > 0 ? (
      <QButton
        variant="ghost"
        size="xs"
        className={styles.morePagesBtn}
        onClick={() => setShowAllRows(true)}
      >
        {t('pageDesign.morePages', { count: hiddenRowCount })}
      </QButton>
    ) : null;

  const top = (
    <div ref={addTriggerWrapRef} className={styles.railAddWrap}>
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
          if (addPopoverOpen) closeAddPopover(true);
          else onAddPopoverOpenChange(true);
        }}
      >
        {t('pageDesign.addPage')}
      </QButton>
    </div>
  );

  const float =
    !isPhone && addPopoverOpen ? (
      <div
        ref={addPopoverRef}
        className={styles.addPopover}
        role="dialog"
        aria-label={t('pageDesign.addPage')}
        data-testid="book-pages-add-popover"
        onKeyDown={(e) => {
          if (e.key === 'Escape' && !e.defaultPrevented) {
            e.preventDefault();
            e.stopPropagation();
            e.nativeEvent.stopImmediatePropagation();
            closeAddPopover(true);
          }
        }}
      >
        {addPageFormContent}
      </div>
    ) : null;

  // Phone picker sheet list reuses the exact same item descriptors with valid listbox ownership.
  const phoneOwnedIds: string[] = [];
  const phoneOptionIds = items.map((it, idx) => {
    if (it.customRow) return null;
    const domId = `${sheetListUid}-opt-${idx}`;
    phoneOwnedIds.push(domId);
    return domId;
  });

  const phoneRail = (
    <>
      <div className={styles.phonePickerBar} data-testid="book-pages-phone-bar">
        <button
          type="button"
          className={styles.phonePickerTrigger}
          data-testid="book-pages-phone-picker-trigger"
          onClick={() => {
            onOpenPicker();
            setPhonePickerOpen(true);
          }}
        >
          <span className={styles.phonePickerTitle}>
            {activeTitle || t('pageDesign.slotTitle')}
          </span>
          <ChevronDown size={15} aria-hidden="true" />
        </button>
        <div ref={addTriggerWrapRef}>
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
        <div className={styles.railList} data-testid="book-pages-rail-list">
          <div
            role="listbox"
            aria-label={t('pageDesign.dialogTitle')}
            aria-owns={phoneOwnedIds.length > 0 ? phoneOwnedIds.join(' ') : undefined}
            className="q-sr-only"
          />
          {items.map((it, idx) => {
            if (it.customRow) {
              return <div key={it.id ?? `custom-${idx}`}>{it.customRow}</div>;
            }
            const entry = visibleRows[idx];
            const selected = it.id === activeRailId;
            return (
              <div key={it.id} className={styles.railEntryWrap}>
                <button
                  id={phoneOptionIds[idx] ?? undefined}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  aria-label={it.ariaLabel}
                  className={`${styles.phoneSheetOption} ${
                    selected ? styles.phoneSheetOptionSelected : ''
                  } ${it.indented ? styles.phoneSheetOptionIndented : ''}`}
                  data-testid={it.testId}
                  onClick={() => {
                    const next = railEntryToTarget(entry, activeTarget.returnToBookOptions);
                    if (next) {
                      setPhonePickerOpen(false);
                      onSelectTarget(next);
                    }
                  }}
                >
                  <span className={styles.phoneSheetOptionText}>{it.label}</span>
                  {it.meta && <span className={styles.phoneSheetOptionMeta}>{it.meta}</span>}
                </button>
                {it.afterRow}
              </div>
            );
          })}
          {morePagesButton}
        </div>
      </QSheet>

      <QSheet
        open={addPopoverOpen}
        size="auto"
        layer="modal"
        onOpenChange={(open) => {
          if (!open) closeAddPopover(true);
        }}
        title={t('pageDesign.addPage')}
        testId="book-pages-add-popover"
      >
        <div className={styles.phoneAddSheetBody}>{addPageFormContent}</div>
      </QSheet>
    </>
  );

  return {
    items,
    top,
    bottom: morePagesButton,
    float,
    phoneRail,
    closeAddPopover,
  };
}
