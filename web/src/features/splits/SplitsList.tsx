import { useCallback, useLayoutEffect, useState } from 'react';
import type { StructuredWarning } from '@/client/types';
import { formatStructuredWarning } from '@/client/humanizeError';
import { useI18n } from '@/i18n';
import { nodeDisplayTitle } from '@/state/structureTree';
import { QBadge, QButton, QWindowedList, useMediaQuery } from '@/ui';
import {
  BookMarked,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Eye,
  EyeOff,
  Merge,
  Pencil,
  TriangleAlert,
} from '@/ui/icons';
import {
  bookOfLeaf,
  canSplitHereAtLeaf,
  edgeMoveAtLeaf,
  excludeBookFromDraft,
  shownBookSubtitle,
  splitAtLeaf,
  toggleLeafPrint,
} from './splitsModel';
import type { SplitsEditor, SplitsFlatRow } from './useSplitsEditor';
import styles from './Splits.module.css';

const FINE_ROW_HEIGHT = 32;
const COARSE_ROW_HEIGHT = 42;

/**
 * The books and their chapters as one windowed grid: rename, exclude, merge and split from each
 * row. Rows report hover and focus to the editor so the volume bar marks the same book or chapter.
 * The grid has one Tab stop, the focused row; arrow keys reach the other rows and a row's controls.
 */
export function SplitsList({ editor }: { editor: SplitsEditor }) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const {
    structure,
    leaves,
    boilerplateIds,
    draft,
    volumes,
    groupMap,
    leafPages,
    keepGroups,
    flatRows,
    collapsedBooks,
    editing,
    focusedRowIdx,
    flashRowKey,
    applying,
    draftPending,
    hasDraftError,
    listRef,
  } = editor;

  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const rowHeight = coarsePointer ? COARSE_ROW_HEIGHT : FINE_ROW_HEIGHT;

  // The desktop settings column can leave less space for the list than a phone sheet does.
  const [stacked, setStacked] = useState(false);
  useLayoutEffect(() => {
    const list = listRef.current?.element;
    if (!list) return;
    const measure = () => setStacked(list.clientWidth < 560);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(list);
    return () => observer.disconnect();
  }, [listRef]);

  // Reserve two lines of estimates or a two-row editor, even while estimates are pending.
  const bookHeight = stacked ? rowHeight + 30 : rowHeight;
  const getRowHeight = useCallback(
    (row: SplitsFlatRow) => (row.kind === 'book' ? bookHeight : rowHeight),
    [bookHeight, rowHeight],
  );

  const formatBookWarningsTip = (warnings: readonly StructuredWarning[]) => {
    const ordered = [...warnings].sort((a, b) => {
      const aLim = a.detail?.kind === 'split_compile_limit_exceeded' ? 0 : 1;
      const bLim = b.detail?.kind === 'split_compile_limit_exceeded' ? 0 : 1;
      return aLim - bLim;
    });
    return ordered
      .map((w) => {
        if (w.detail?.kind === 'split_compile_limit_exceeded') {
          return t('warn.bookOverLimit', { max: formatNumber(w.detail.max_pages, 0) });
        }
        return formatStructuredWarning(w, i18n);
      })
      .join(' ');
  };

  // Roving tabindex across rows; Left and Right move between a row's buttons.
  const handleGridKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (editing !== null) return;
    if (flatRows.length === 0) return;

    const moveFocusToRow = (nextIdx: number) => {
      const clamped = Math.max(0, Math.min(flatRows.length - 1, nextIdx));
      editor.setFocusedRowIdx(clamped);
      listRef.current?.scrollToIndex(clamped, 'nearest');
      window.requestAnimationFrame(() => {
        const el = listRef.current?.element?.querySelector<HTMLElement>(
          `[data-row-index="${clamped}"]`,
        );
        el?.focus();
      });
    };

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      moveFocusToRow(focusedRowIdx + 1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      moveFocusToRow(focusedRowIdx - 1);
    } else if (e.key === 'Home') {
      e.preventDefault();
      moveFocusToRow(0);
    } else if (e.key === 'End') {
      e.preventDefault();
      moveFocusToRow(flatRows.length - 1);
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      const rowEl = (e.target as HTMLElement)?.closest<HTMLElement>('[role="row"]');
      if (!rowEl) return;
      const controls = [...rowEl.querySelectorAll<HTMLElement>('button, [role="note"][tabindex]')];
      if (controls.length === 0) return;
      const curIdx = controls.indexOf(document.activeElement as HTMLElement);
      if (e.key === 'ArrowRight') {
        e.preventDefault();
        controls[Math.min(controls.length - 1, curIdx + 1)]?.focus();
      } else {
        e.preventDefault();
        if (curIdx <= 0) rowEl.focus();
        else controls[curIdx - 1]?.focus();
      }
    }
  };

  const commitEditing = () => editor.edit(() => null);
  const tabStopIdx = Math.min(focusedRowIdx, flatRows.length - 1);

  return (
    <div className={styles.listWrap}>
      <QWindowedList
        items={flatRows}
        rowHeight={rowHeight}
        getRowHeight={getRowHeight}
        initialHeight={316}
        keepMounted={tabStopIdx}
        listRef={listRef}
        role="grid"
        ariaRowCount={flatRows.length}
        ariaLabel={t('pane.literary')}
        className={styles.listScroller}
        testId="split-chapters-list"
        onVisibleRangeChange={editor.setVisibleRowRange}
        onKeyDown={handleGridKeyDown}
        onPointerLeave={() => editor.setLinked(null, null)}
        itemKey={(row) =>
          row.kind === 'book' ? `book-${row.bookIdx}` : `leaf-${leaves[row.leafIdx].node.id}`
        }
        renderItem={(row, rowIndex) => {
          const isTabStop = rowIndex === tabStopIdx;

          if (row.kind === 'book') {
            const b = row.bookIdx;
            const book = draft.books[b];
            const vol = volumes[b];
            const bookNum = b + 1;
            const collapsed = collapsedBooks.has(b);
            const badgeText = t('pane.volBadge', { id: bookNum });
            const shownTitle = book.title || t('structure.untitledVolume');
            const shownSub = shownBookSubtitle(book, vol);
            const showSub = Boolean(shownSub && shownSub !== badgeText);
            const isEditingThis = editing?.bookIdx === b;
            const bookWarns = vol?.structured_warnings ?? [];

            return (
              <div
                role="row"
                aria-rowindex={rowIndex + 1}
                tabIndex={isEditingThis ? -1 : isTabStop ? 0 : -1}
                data-row-index={rowIndex}
                data-testid={`split-book-${bookNum}`}
                data-stacked={stacked ? '' : undefined}
                style={{ height: bookHeight }}
                className={`${styles.bookRow} ${flashRowKey === `book-${b}` ? styles.rowFlash : ''}`}
                onPointerEnter={() => editor.setLinked(b, null)}
                onFocus={() => {
                  editor.setFocusedRowIdx(rowIndex);
                  editor.setLinked(b, null);
                }}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing || e.repeat) return;
                  if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === 'F2')) {
                    e.preventDefault();
                    editor.startEditing(b);
                  }
                }}
              >
                <span role="gridcell" className={styles.cell}>
                  <button
                    type="button"
                    tabIndex={-1}
                    className={styles.bookChevron}
                    aria-expanded={!collapsed}
                    aria-label={badgeText}
                    onClick={() => editor.toggleCollapsed(b)}
                  >
                    {collapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                  </button>

                  <QBadge tone="accent">{badgeText}</QBadge>
                </span>

                {isEditingThis ? (
                  <div
                    role="gridcell"
                    className={styles.editInlineRow}
                    onKeyDown={(e) => {
                      if (e.key !== 'Enter' && e.key !== 'Escape') return;
                      e.stopPropagation();
                      if (e.nativeEvent.isComposing || e.repeat) return;
                      e.preventDefault();
                      e.currentTarget.closest<HTMLElement>('[role="row"]')?.focus({ preventScroll: true });
                      if (e.key === 'Enter') commitEditing();
                      else editor.cancelEditing();
                    }}
                  >
                    <input
                      type="text"
                      className={styles.editInlineInput}
                      aria-label={t('structure.volumeTitle')}
                      placeholder={t('structure.volumeTitle')}
                      value={editing.title}
                      autoFocus
                      onChange={(e) => editor.setEditing({ ...editing, title: e.target.value })}
                    />
                    <input
                      type="text"
                      className={styles.editInlineInput}
                      aria-label={t('structure.volumeSubtitle')}
                      placeholder={t('structure.volumeSubtitle')}
                      value={editing.subtitle}
                      onChange={(e) => editor.setEditing({ ...editing, subtitle: e.target.value })}
                    />
                    <input
                      type="text"
                      className={styles.editInlineInput}
                      aria-label={t('structure.volumeAuthor')}
                      placeholder={t('structure.volumeAuthor')}
                      value={editing.authorLine}
                      onChange={(e) => editor.setEditing({ ...editing, authorLine: e.target.value })}
                    />
                    <QButton
                      variant="primary"
                      size="xs"
                      icon={<Check size={12} />}
                      ariaLabel={t('common.apply')}
                      title={t('common.apply')}
                      onClick={commitEditing}
                    />
                  </div>
                ) : (
                  <>
                    <span role="gridcell" className={styles.cell}>
                      <span className={styles.bookName} onDoubleClick={() => editor.startEditing(b)}>
                        <span className={styles.bookTitleText}>{shownTitle}</span>
                        {showSub && <span className={styles.bookSubtitleText}>{` · ${shownSub}`}</span>}
                      </span>

                      {bookWarns.length > 0 && (
                        <QBadge
                          tone="warn"
                          focusable
                          tabStop={false}
                          ariaLabel={tp('status.warnings', bookWarns.length)}
                          title={formatBookWarningsTip(bookWarns)}
                          testId={`split-book-warn-${bookNum}`}
                        >
                          <TriangleAlert size={12} aria-hidden="true" />
                        </QBadge>
                      )}
                    </span>

                    {vol && (
                      <span role="gridcell" className={styles.bookStats}>
                        <span>{tp('pane.chaptersCount', vol.chapter_count)}</span>
                        <span aria-hidden="true">·</span>
                        <span
                          className={`${styles.estPages} ${styles.pendingText}`}
                          data-pending={draftPending ? '' : undefined}
                          data-q-tip={t('status.estimatedTip')}
                        >
                          {t('pane.estPages', { pages: formatNumber(vol.estimated_pages, 0) })}
                        </span>
                        <span aria-hidden="true">·</span>
                        <span>{tp('status.sigs', vol.estimated_signature_plan.sheets_per_sig.length)}</span>
                        <span aria-hidden="true">·</span>
                        <span>{tp('status.blanksEst', vol.estimated_signature_plan.blank_pages)}</span>
                        <span aria-hidden="true">·</span>
                        <span>{t('status.spine', { mm: formatNumber(vol.estimated_spine_mm, 1) })}</span>
                      </span>
                    )}

                    <span role="gridcell" className={styles.rowBtns}>
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<Pencil size={12} />}
                        ariaLabel={t('structure.renameNode')}
                        title={t('structure.renameNode')}
                        held={applying}
                        tabStop={false}
                        testId={`split-rename-${bookNum}`}
                        onClick={() => editor.startEditing(b)}
                      />
                      {draft.books.length > 1 && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={<EyeOff size={12} />}
                          ariaLabel={t('pane.excludeChapterAria', { title: badgeText })}
                          title={t('pane.excludeChapterTip')}
                          held={applying}
                          tabStop={false}
                          testId={`split-exclude-book-${bookNum}`}
                          onClick={() => editor.editFromHeader(b, (base) => excludeBookFromDraft(base, b, leaves))}
                        />
                      )}
                      {b > 0 && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={<Merge size={12} />}
                          ariaLabel={t('structure.splitMerge', { prev: b })}
                          title={t('structure.splitMerge', { prev: b })}
                          held={applying}
                          tabStop={false}
                          testId={`split-merge-${bookNum}`}
                          onClick={() => editor.mergeBook(b)}
                        />
                      )}
                    </span>
                  </>
                )}
              </div>
            );
          }

          const leaf = leaves[row.leafIdx];
          const leafId = leaf.node.id;
          const excluded = draft.excludedIds.has(leafId);
          const isBp = boilerplateIds.has(leafId);
          const groupTitle = groupMap.get(leafId)?.groupTitle ?? null;
          const estPages = leafPages.get(leafId) ?? 0;
          const canSplitHere = canSplitHereAtLeaf(row.leafIdx, draft, leaves, keepGroups, groupMap);
          const isSolePrinted = !excluded && leaves.length - draft.excludedIds.size <= 1;
          const chapterTitle = nodeDisplayTitle(leaf.node);

          return (
            <div
              role="row"
              aria-rowindex={rowIndex + 1}
              tabIndex={isTabStop ? 0 : -1}
              data-row-index={rowIndex}
              data-testid={`split-node-${leafId}`}
              style={{ height: rowHeight }}
              className={`${styles.chapterRow} ${excluded ? styles.chapterRowExcluded : ''} ${
                flashRowKey === `leaf-${leafId}` ? styles.rowFlash : ''
              }`}
              onPointerEnter={() => editor.setLinked(row.bookIdx, row.leafIdx)}
              onFocus={() => {
                editor.setFocusedRowIdx(rowIndex);
                editor.setLinked(row.bookIdx, row.leafIdx);
              }}
            >
              <span role="gridcell" className={styles.cell}>
                <span className={styles.chapterTitle}>{chapterTitle}</span>
                {groupTitle && <span className={styles.chapterGroup}>{groupTitle}</span>}
                {isBp && <QBadge tone="warn">{t('pane.boilerplateTag')}</QBadge>}
                {excluded && <QBadge tone="neutral">{t('pane.excludedTag')}</QBadge>}
              </span>
              <span
                role="gridcell"
                className={`${styles.chapterPages} ${styles.pendingText}`}
                data-pending={draftPending ? '' : undefined}
              >
                {!excluded && !hasDraftError && estPages > 0
                  ? t('pane.estPages', { pages: formatNumber(estPages, 0) })
                  : ''}
              </span>
              <span role="gridcell" className={styles.cell}>
                <SplitsEdgeArrows editor={editor} leafIdx={row.leafIdx} />
                <span className={styles.splitSlot}>
                  {canSplitHere && (
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<BookMarked size={12} />}
                      ariaLabel={t('structure.splitAtCurrent')}
                      title={t('structure.splitAtCurrent')}
                      held={applying}
                      tabStop={false}
                      testId={`split-here-${leafId}`}
                      onClick={() =>
                        editor.editFromChapter(row.leafIdx, (base) => splitAtLeaf(base, row.leafIdx, structure.title))
                      }
                    />
                  )}
                </span>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={excluded ? <EyeOff size={12} /> : <Eye size={12} />}
                  ariaLabel={
                    excluded
                      ? t('pane.includeChapterAria', { title: chapterTitle })
                      : t('pane.excludeChapterAria', { title: chapterTitle })
                  }
                  title={
                    isSolePrinted
                      ? t('structure.splitMinOne')
                      : excluded
                        ? t('pane.includeChapterTip')
                        : t('pane.excludeChapterTip')
                  }
                  disabled={isSolePrinted}
                  held={!isSolePrinted && applying}
                  tabStop={false}
                  testId={`split-toggle-${leafId}`}
                  onClick={() => editor.editFromChapter(row.leafIdx, (base) => toggleLeafPrint(base, row.leafIdx, leaves))}
                />
              </span>
            </div>
          );
        }}
      />
    </div>
  );
}

/**
 * A chapter row's book-edge arrows: up moves the chapter and every chapter above it in its book to
 * the book before, down moves it and every chapter below it to the book after. An arrow shows only
 * where its move is legal (`edgeMoveAtLeaf`); its slot stays while empty so the row's buttons line up.
 */
function SplitsEdgeArrows({ editor, leafIdx }: { editor: SplitsEditor; leafIdx: number }) {
  const { t } = useI18n();
  const { draft, leaves, keepGroups, groupMap, applying } = editor;
  const book = bookOfLeaf(leafIdx, draft.splitIndices) + 1;
  const arrows = [
    { dir: 'up', icon: <ChevronUp size={12} />, label: t('structure.splitMoveUp', { book: book - 1 }) },
    { dir: 'down', icon: <ChevronDown size={12} />, label: t('structure.splitMoveDown', { book: book + 1 }) },
  ] as const;
  return arrows.map(({ dir, icon, label }) => (
    <span key={dir} className={styles.edgeSlot}>
      {edgeMoveAtLeaf(leafIdx, dir, draft, leaves, keepGroups, groupMap) && (
        <QButton
          variant="ghost"
          size="xs"
          icon={icon}
          ariaLabel={label}
          title={label}
          held={applying}
          tabStop={false}
          testId={`split-edge-${dir}-${leaves[leafIdx].node.id}`}
          onClick={() => editor.moveEdge(leafIdx, dir)}
        />
      )}
    </span>
  ));
}
