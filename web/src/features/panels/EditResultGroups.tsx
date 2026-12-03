import { ChevronDown, ChevronRight } from '@/ui/icons';
import { useEffect, useState } from 'react';
import type { DiffSegment, TypographyDiffSample } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import styles from './EditToolPanel.module.css';

/** Items fetched per page when a chapter group opens or shows more. */
export const GROUP_PAGE_SIZE = 20;

/** One page of a chapter's changed items, as the engine returns them. */
export interface GroupPage {
  samples: TypographyDiffSample[];
  samples_total?: number;
}

/** Fetches a chapter's items from `offset`, GROUP_PAGE_SIZE at a time, with the panel's query. */
export type LoadGroupPage = (nodeId: number, offset: number) => Promise<GroupPage | null>;

export interface GroupRow {
  nodeId: number;
  title: string;
  /** Changes (Smart Typography) or matches (Find & Replace) in this chapter. */
  count: number;
}

/** Shows whitespace in a change chip, where a bare space would read as nothing. */
function visible(text: string): string {
  return text.replace(/ /g, '␣').replace(/\n/g, '↵') || '∅';
}

/** The distinct `before → after` pairs of a block's changes, most frequent first. */
function changePairs(segments: DiffSegment[]): Array<{ pair: string; count: number }> {
  const counts = new Map<string, number>();
  for (const s of segments) {
    if (s.after === undefined) continue;
    const pair = `${visible(s.text)} → ${visible(s.after)}`;
    counts.set(pair, (counts.get(pair) ?? 0) + 1);
  }
  return Array.from(counts, ([pair, count]) => ({ pair, count }))
    .sort((a, b) => b.count - a.count)
    .slice(0, 4);
}

function DiffCard({
  sample,
  dir,
  onJump,
}: {
  sample: TypographyDiffSample;
  dir: 'ltr' | 'rtl';
  onJump: () => void;
}) {
  const { t } = useI18n();
  const segments: DiffSegment[] = sample.segments ?? [
    { text: sample.before, after: sample.after },
  ];
  const pairs = changePairs(segments);
  return (
    <button
      type="button"
      className={styles.diffCardBtn}
      data-testid={`diff-card-${sample.node_id}-${sample.block_index ?? 'title'}`}
      data-q-tip={t('edit.clickToJump')}
      onClick={onJump}
    >
      <div className={styles.diffCardHead}>
        <span className={styles.diffLoc}>
          {sample.block_index !== null && sample.block_index !== undefined
            ? `¶ ${sample.block_index + 1}`
            : t('edit.titleItem')}
        </span>
      </div>

      {pairs.length > 0 && (
        <div className={styles.diffChangeChips}>
          {pairs.map((p) => (
            <span key={p.pair} className={styles.diffGlyphChip}>
              {p.pair}
              {p.count > 1 ? ` ×${p.count}` : ''}
            </span>
          ))}
        </div>
      )}

      <div className={styles.diffRows}>
        <div className={styles.diffRowBefore}>
          <span className={styles.diffRowTag}>{t('edit.diffNow')}</span>
          <span className={styles.diffRowText} dir={dir}>
            {segments.map((seg, i) =>
              seg.after === undefined ? (
                <span key={i}>{seg.text}</span>
              ) : (
                <mark key={i} className={styles.diffMarkDel}>
                  {seg.text}
                </mark>
              ),
            )}
          </span>
        </div>
        <div className={styles.diffRowAfter}>
          <span className={styles.diffRowTag}>{t('edit.diffNew')}</span>
          <span className={styles.diffRowText} dir={dir}>
            {segments.map((seg, i) =>
              seg.after === undefined ? (
                <span key={i}>{seg.text}</span>
              ) : seg.after ? (
                <mark key={i} className={styles.diffMarkIns}>
                  {seg.after}
                </mark>
              ) : null,
            )}
          </span>
        </div>
      </div>
    </button>
  );
}

function ResultGroup({
  row,
  isOpen,
  onToggle,
  loadPage,
  onApply,
  applying,
  dir,
}: {
  row: GroupRow;
  isOpen: boolean;
  onToggle: () => void;
  loadPage: LoadGroupPage;
  onApply: () => void;
  applying: boolean;
  dir: 'ltr' | 'rtl';
}) {
  const { t, tp } = useI18n();
  const { diagnostics, jumpToBlock } = useStudioShallow((s) => ({
    diagnostics: s.diagnostics,
    jumpToBlock: s.jumpToBlock,
  }));
  const [page, setPage] = useState<{ query: LoadGroupPage; items: TypographyDiffSample[]; total: number } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);

  // (Re)load the first page whenever the group opens or the panel's query changes.
  useEffect(() => {
    if (!isOpen) return;
    let cancelled = false;
    void loadPage(row.nodeId, 0).then((res) => {
      if (!cancelled && res) {
        setPage({
          query: loadPage,
          items: res.samples,
          total: res.samples_total ?? res.samples.length,
        });
      }
    });
    return () => {
      cancelled = true;
    };
  }, [isOpen, loadPage, row.nodeId]);

  const title = row.title;
  const metric = diagnostics?.chapters.find((c) => c.node_id === row.nodeId);
  const pageRange = metric
    ? metric.start_page === metric.end_page
      ? t('canvas.pageNum', { page: metric.start_page })
      : t('canvas.pageRange', { pages: `${metric.start_page}–${metric.end_page}` })
    : null;
  // A page from an older query stays on screen until the new one lands, so the list never blinks.
  const items = page?.items ?? [];
  const current = page?.query === loadPage;

  const showMore = async () => {
    setLoadingMore(true);
    const res = await loadPage(row.nodeId, items.length);
    setLoadingMore(false);
    if (res) {
      setPage((prev) =>
        prev && prev.query === loadPage
          ? { ...prev, items: [...prev.items, ...res.samples] }
          : prev,
      );
    }
  };

  return (
    <section className={styles.editGroup} data-open={isOpen ? '' : undefined}>
      <div className={styles.editGroupHead}>
        <button
          type="button"
          className={styles.editGroupToggle}
          aria-expanded={isOpen}
          data-testid={`edit-group-${row.nodeId}`}
          onClick={onToggle}
        >
          {isOpen ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}
          <span className={styles.editGroupTitle}>{title}</span>
          {pageRange && <span className={styles.diffPage}>{pageRange}</span>}
          <span className={styles.editGroupCount}>{tp('edit.matchesSummary', row.count)}</span>
        </button>
        <QButton
          variant="ghost"
          size="xs"
          disabled={applying}
          ariaLabel={t('common.colonPair', { a: t('common.apply'), b: title })}
          testId={`edit-group-apply-${row.nodeId}`}
          onClick={onApply}
        >
          {t('common.apply')}
        </QButton>
      </div>
      {isOpen && (
        <div className={styles.editGroupBody} aria-busy={!current}>
          {page === null && <span className={styles.rightPanelSummary}>{t('common.loading')}</span>}
          {items.map((s, idx) => (
            <DiffCard
              key={`${s.node_id}-${s.block_index ?? 't'}-${idx}`}
              sample={s}
              dir={dir}
              onJump={() => void jumpToBlock(s.node_id, s.block_index ?? 0)}
            />
          ))}
          {current && page && items.length < page.total && (
            <QButton
              variant="ghost"
              size="xs"
              disabled={loadingMore}
              testId={`edit-group-more-${row.nodeId}`}
              onClick={() => void showMore()}
            >
              {t('edit.showMore')}
            </QButton>
          )}
        </div>
      )}
    </section>
  );
}

/** Results grouped by chapter in reading order; a group loads its items when opened. */
export function EditResultGroups({
  rows,
  openNodes,
  onToggle,
  loadPage,
  onApply,
  applying,
  dir,
}: {
  rows: GroupRow[];
  openNodes: ReadonlySet<number>;
  onToggle: (nodeId: number) => void;
  loadPage: LoadGroupPage;
  onApply: (nodeId: number) => void;
  applying: boolean;
  dir: 'ltr' | 'rtl';
}) {
  return (
    <div className={styles.diffListFull}>
      {rows.map((row) => (
        <ResultGroup
          key={row.nodeId}
          row={row}
          isOpen={openNodes.has(row.nodeId)}
          onToggle={() => onToggle(row.nodeId)}
          loadPage={loadPage}
          onApply={() => onApply(row.nodeId)}
          applying={applying}
          dir={dir}
        />
      ))}
    </div>
  );
}
