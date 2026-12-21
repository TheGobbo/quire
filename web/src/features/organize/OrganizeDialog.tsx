import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { NodeSummary, StructureReport } from '@/client/types';
import { FullTreeDialog } from '@/features/FullTreeDialog';
import { useInFlight } from '@/features/ribbon/useInFlight';
import { nodeKindOptions } from '@/features/structure/nodeKinds';
import { useDirtyGuard, useDirtyState, useLiveState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { findNodeSummary, nodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QBadge, QButton, QCheckbox, QDialog, QInput, QSegmentedControl, QSelect, QSwitch,
  QWindowedList, type QWindowedListHandle, useMediaQuery,
} from '@/ui';
import { ChevronRight } from '@/ui/icons';
import {
  type Filter, filterRows, type OrganizeItem, organizeRows, selectedSections,
} from './organizeModel';
import styles from './OrganizeDialog.module.css';

export function OrganizeDialog() {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const close = () => store.getState().setOrganizeOpen(false);
  return (
    <FullTreeDialog retainDuringRefresh title={t('organize.title')} testId="organize" size="xl" onClose={close}>
      {(structure, refreshing) => <Organizer structure={structure} refreshing={refreshing} close={close} />}
    </FullTreeDialog>
  );
}

function Organizer({ structure, refreshing, close }: {
  structure: StructureReport;
  refreshing: boolean;
  close: () => void;
}) {
  const { t, tp, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const { images, structuralBusy, projectGen, hasTextDrafts } = useStudioShallow((s) => ({
    images: s.images, structuralBusy: s.structuralBusy, projectGen: s.projectGen,
    hasTextDrafts: Object.keys(s.textDrafts).length > 0,
  }));
  const [pending, run] = useInFlight();
  const [filter, setFilter] = useState<Filter>('all');
  const [query, setQuery] = useState('');
  const [selection, setSelection] = useState<Set<number>>(new Set());
  const [rename, setRename, readRename] = useLiveState<{ node: NodeSummary; text: string } | null>(null);
  const [dirty, setDirty, isDirty] = useDirtyState();
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<QWindowedListHandle>(null);
  const compact = useMediaQuery('(max-width: 760px)');
  const busy = refreshing || pending || structuralBusy;
  const held = busy || dirty;
  const canSplit = structure.capabilities.can_split_volumes;
  const { rows, counts } = useMemo(() => organizeRows(structure, images), [structure, images]);
  const items = useMemo(() => filterRows(rows, filter, query, structure.volumes.length > 1),
    [rows, filter, query, structure.volumes.length]);
  const { selected, group, leaves, merge } = useMemo(() => selectedSections(rows, selection), [rows, selection]);
  const mergeTip = hasTextDrafts ? t('structure.saveDraftsFirst')
    : selected.length !== 1 || !leaves.length ? t('organize.oneChapter')
    : !merge ? t('tip.mergePreviousUnavailable') : undefined;
  const filters = [
    { value: 'all', label: t('organize.all') },
    { value: 'boilerplate', label: t('pane.boilerplateTag') },
    { value: 'excluded', label: t('pane.excludedTag') },
    { value: 'lowDpi', label: t('images.dpiCritical') },
  ] as const;
  const options = filters.map(({ value, label }) => ({
    value, label: value === 'all' ? label : `${label} (${formatNumber(counts[value], 0)})`,
    testId: `organize-filter-${value}`,
  }));
  useEffect(() => { list.current?.scrollToIndex(0, 'start'); }, [filter, query]);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, [rename?.node.id]);

  const clear = () => setSelection(new Set());
  const cancel = () => {
    setRename(null);
    setDirty(false);
  };
  const guard = useDirtyGuard(dirty, cancel, isDirty);
  const write = (command: () => Promise<boolean>, onSuccess?: () => void) =>
    run(async () => {
      const state = store.getState();
      if (state.structuralBusy || state.projectGen !== projectGen) return;
      if (await command() && store.getState().projectGen === projectGen) onSuccess?.();
    });
  const commit = () => {
    const draft = readRename();
    if (!draft || busy) return;
    const title = draft.text.trim();
    if (title === draft.node.title.trim()) return cancel();
    if (!title) return input.current?.focus();
    void write(() => store.getState().updateNode(draft.node.id, title), cancel);
  };
  const toggle = (id: number, checked: boolean) => setSelection((current) => {
    const next = new Set(current);
    if (checked) next.add(id);
    else next.delete(id);
    return next;
  });
  const bulk = (exclude: boolean) => {
    const ids = leaves.filter((row) => row.excluded !== exclude).map((row) => row.node.id);
    // Remove later chapters first so each excluded opener can anchor to a surviving neighbour.
    if (exclude) ids.reverse();
    const emptiesBook = exclude && structure.volumes.some(({ node_ids }) =>
      node_ids?.length && node_ids.every((id) => selection.has(id)));
    return (
      <QButton
        size="xs"
        testId={exclude ? 'organize-exclude' : 'organize-include'}
        disabled={!canSplit || !ids.length || emptiesBook}
        title={emptiesBook ? t('errors.wouldEmptyBook', { dialog: t('structure.explicitTitle') }) : undefined}
        held={held}
        onClick={() => write(() => store.getState().setNodeExcluded(ids, exclude), clear)}
      >
        {t(exclude ? 'organize.exclude' : 'organize.include')}
      </QButton>
    );
  };

  const render = (item: OrganizeItem) => {
    if ('header' in item) {
      const book = item.header;
      const label = t('structure.splitBookSubtitle', { n: formatNumber(book.volume_id, 0) });
      return (
        <div className={styles.book} data-testid={`organize-book-${book.volume_id}`}>
          <strong>{label}</strong>
          <span data-q-user-text="">{[book.title, book.subtitle].filter((s) => s && s !== label).join(' · ')}</span>
          <span>{t('pane.estPages', { pages: formatNumber(book.estimated_pages, 0) })}</span>
        </div>
      );
    }
    const { node, depth, excluded, lowDpi, boilerplate } = item;
    const { id, kind } = node;
    const title = nodeDisplayTitle(node);
    const container = node.children.length > 0;
    const checked = selection.has(id);
    return (
      <div
        className={styles.row}
        data-testid={`organize-row-${id}`}
        data-selected={checked || undefined}
        data-container={container || undefined}
        data-excluded={excluded || undefined}
        role="group"
        aria-label={title}
      >
        <QCheckbox
          label={t('organize.select', { title })} hideLabel checked={checked} disabled={held}
          testId={`organize-check-${id}`} onChange={(next) => toggle(id, next)}
        />
        <div className={styles.name} style={{ paddingInlineStart: Math.min(depth, 4) * 12 }}>
          {rename?.node.id === id ? (
            <QInput
              inputRef={input}
              value={rename.text}
              readOnly={busy}
              testId={`organize-input-${id}`}
              ariaLabel={t('structure.nodeTitle')}
              invalid={Boolean(node.title.trim() && !rename.text.trim())}
              onChange={(text) => {
                setRename({ node, text });
                setDirty(text.trim() !== node.title.trim());
              }}
              onEnter={commit}
              onBlur={commit}
              onKeyDown={(event) => {
                if (event.key !== 'Escape') return;
                event.preventDefault();
                event.stopPropagation();
                if (!busy) cancel();
              }}
            />
          ) : (
            <button
              type="button" className={styles.title} data-q-user-text="" data-q-tip={title}
              disabled={held} data-testid={`organize-title-${id}`}
              onClick={() => setRename({ node, text: node.title })}
            >{title}</button>
          )}
        </div>
        <div className={styles.meta}>
          <span>{tp('structure.wordsShort', node.word_count, { count: formatNumber(node.word_count, 0) })}</span>
          {boilerplate && <QBadge>{t('pane.boilerplateTag')}</QBadge>}
          {lowDpi && <QBadge tone="warn">{t('images.dpiCritical')}</QBadge>}
        </div>
        <div className={styles.kind}>
          <QSelect
            compact value={kind} options={nodeKindOptions(kind, container, t)}
            ariaLabel={t('structure.nodeKind')} disabled={held} testId={`organize-kind-${id}`}
            onChange={(next) => {
              if (next !== kind) void write(() => store.getState().updateNode(id, undefined, next));
            }}
          />
        </div>
        <div className={styles.actions}>
          {container ? (
            <>
              <QButton
                size="xs" variant="ghost" held={held} testId={`organize-divider-${id}`}
                onClick={() => store.getState().setPageDesignTarget({ kind: 'divider_page', nodeId: id, title })}
              >{t('section.dividerPageItem')}</QButton>
              <QButton
                size="xs" held={held} testId={`organize-ungroup-${id}`}
                onClick={() => write(() => store.getState().ungroupLiterary(id), clear)}
              >{t('structure.ungroupSelected')}</QButton>
            </>
          ) : (
            <>
              <QSwitch
                label={t('slip.inPrint')} checked={!excluded} disabled={held || !canSplit}
                testId={`organize-print-${id}`}
                onChange={(next) => void write(() => store.getState().setNodeExcluded(id, !next))}
              />
              <QButton
                size="xs" variant="ghost" held={held} testId={`organize-open-${id}`}
                onClick={() => run(async () => {
                  const state = store.getState();
                  if (state.structure?.tree_truncated && !findNodeSummary(state.structure.tree, id)) {
                    // The title slip and Section Menu need this chapter in the navigator's tree.
                    if (!await state.loadAllTreeNodes() || store.getState().projectGen !== projectGen) return;
                  }
                  close();
                  await store.getState().selectNode(id, true);
                })}
              >{t('common.open')} <ChevronRight size={13} /></QButton>
            </>
          )}
        </div>
      </div>
    );
  };

  const rowHeight = compact ? 120 : 52;
  const getRowHeight = useCallback((item: OrganizeItem) => 'header' in item ? 40 : rowHeight, [rowHeight]);
  const filterProps = {
    options, value: filter, onChange: setFilter, disabled: held,
    ariaLabel: t('organize.filter'), testId: 'organize-filter',
  };
  return (
    <QDialog
      open size="xl" bodyLayout="fill" title={t('organize.title')} testId="organize-dialog"
      dismissDisabled={busy} dirtyGuard={guard} onOpenChange={(open) => { if (!open) close(); }}
      footer={({ requestClose }) => (
        <>
          {selected.length > 0 && (
            <div className={styles.bulk}>
              <strong role="status">{tp('structure.groupSelectedCount', selected.length)}</strong>
              <QButton
                size="xs" disabled={!group.isContiguous} held={held} testId="organize-group"
                title={group.isContiguous ? undefined : t('organize.adjacent')}
                onClick={() => store.getState().setGroupNodesOpen(true, group.orderedIds[0], group.orderedIds)}
              >{t('section.groupItem')}</QButton>
              {bulk(true)}
              {bulk(false)}
              <QButton
                size="xs" disabled={Boolean(mergeTip)} held={held} title={mergeTip} testId="organize-merge"
                onClick={() => merge && write(() => store.getState().mergeNodeWithPrevious(merge.id), clear)}
              >{t('structure.mergePrevious')}</QButton>
              <QButton size="xs" variant="ghost" held={held} onClick={clear} testId="organize-clear">
                {t('organize.clear')}
              </QButton>
            </div>
          )}
          <QButton dialogDismiss disabled={busy} onClick={requestClose} testId="organize-close">
            {t('common.close')}
          </QButton>
        </>
      )}
    >
      <div className={styles.tools}>
        {compact ? <QSelect<Filter> {...filterProps} /> : <QSegmentedControl<Filter> {...filterProps} />}
        <QInput
          type="search" className={styles.search} value={query} readOnly={held} onChange={setQuery}
          ariaLabel={t('organize.search')} placeholder={t('organize.search')} testId="organize-search"
        />
        <QButton
          size="xs" variant="ghost" held={held} disabled={!canSplit} testId="organize-split-books"
          onClick={() => run(() => store.getState().openSplitEditor())}
        >{t('organize.splitBooks')}</QButton>
      </div>
      {items.length ? (
        <QWindowedList
          listRef={list} items={items} className={styles.list} rowHeight={rowHeight} testId="organize-list"
          keepMounted={rename ? items.findIndex((item) => 'node' in item && item.node.id === rename.node.id) : undefined}
          getRowHeight={structure.volumes.length > 1 ? getRowHeight : undefined}
          itemKey={(item) => 'header' in item ? `book-${item.header.volume_id}` : item.node.id}
          renderItem={render}
        />
      ) : <p role="status">{t('organize.empty')}</p>}
    </QDialog>
  );
}
