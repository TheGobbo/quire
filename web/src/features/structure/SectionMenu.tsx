import { useEffect, useState } from 'react';
import type { Translate } from '@/i18n';
import { useI18n } from '@/i18n';
import {
  canStartBookAt,
  findNodeSummary,
  findPrecedingSibling,
  hasOwnContent,
  nodeDisplayTitle,
  printedNodeIds,
} from '@/state/structureTree';
import { type StudioStore, useStudioStoreApi } from '@/state/studioStore';
import { More } from '@/ui/icons';
import { type QMenuItem, QMenu } from '@/ui/QMenu';

/**
 * Where the menu sits. A navigator row offers every action on its node; the shown chapter's own
 * title slip edits title, kind and print inclusion in place, so it leaves those out.
 */
export type SectionMenuSurface = 'row' | 'slip';

export type SectionAction =
  | 'edit'
  | 'merge'
  | 'startBook'
  | 'group'
  | 'selectBlocks'
  | 'include'
  | 'exclude'
  | 'divider'
  | 'ungroup';

/**
 * The actions one section offers, read from the store as the menu opens. Every rule comes from
 * the core report (`can_merge_with_previous`, the books' `node_ids`), never a mirror of it.
 */
export function sectionMenuItems(
  s: StudioStore,
  nodeId: number,
  surface: SectionMenuSurface,
  t: Translate,
): QMenuItem<SectionAction>[] {
  const structure = s.structure;
  if (!structure) return [];
  const chapter = surface === 'slip' && s.activeChapter?.node_id === nodeId ? s.activeChapter : null;
  const node = chapter ? null : findNodeSummary(structure.tree, nodeId);
  const section = chapter ?? node;
  if (!section) return [];
  const busy = s.structuralBusy;
  const pending = { disabled: busy, detail: busy ? t('edit.waitForChange') : undefined };
  const testId = (action: SectionAction) => `section-menu-${action}-${nodeId}`;
  const items: QMenuItem<SectionAction>[] = [];
  const container = chapter?.is_container || node?.children.length;
  if (surface === 'row' || container) {
    items.push({ value: 'edit', label: t('section.editItem'), ...pending, testId: testId('edit') });
  }
  if (container) {
    items.push({
      value: 'divider',
      label: t('section.dividerPageItem'),
      disabled: !s.capabilities.can_typeset || busy,
      detail: !s.capabilities.can_typeset ? t('ribbon.pdfOnlyEpub') : pending.detail,
      testId: testId('divider'),
    });
  } else {
    const canMerge = s.capabilities.can_typeset &&
      (chapter ? chapter.prev_neighbor?.can_merge_up : node?.can_merge_with_previous);
    const drafts = Object.keys(s.textDrafts).length > 0;
    const previous = canMerge ? chapter?.prev_neighbor ?? findPrecedingSibling(structure.tree, nodeId) : null;
    items.push({
      value: 'merge',
      label: previous
        ? t('section.mergeUpInto', { title: nodeDisplayTitle(previous) })
        : t('structure.mergePrevious'),
      detail: !canMerge
        ? t('tip.mergePreviousUnavailable')
        : drafts
          ? t('structure.saveDraftsFirst')
          : pending.detail,
      disabled: !canMerge || drafts || busy,
      testId: testId('merge'),
    });
    const canSplit = chapter
      ? structure.volumes.some((v) => (v.node_ids?.indexOf(nodeId) ?? -1) > 0)
      : canStartBookAt(structure, nodeId);
    if (s.capabilities.can_split_volumes && canSplit) {
      items.push({
        value: 'startBook',
        label: t('section.startBookHere'),
        ...pending,
        testId: testId('startBook'),
      });
    }
  }
  items.push({ value: 'group', label: t('section.groupItem'), ...pending, testId: testId('group') });
  if (container) {
    items.push({ value: 'ungroup', label: t('structure.ungroupSelected'), ...pending, testId: testId('ungroup') });
  }
  if (!hasOwnContent(section)) return items;
  if (surface === 'slip' && s.capabilities.can_typeset && s.textSelection?.nodeId !== nodeId) {
    items.push({ value: 'selectBlocks', label: t('edit.selectBlocks'), ...pending, testId: testId('selectBlocks') });
  }
  if (surface === 'row') {
    const printed = printedNodeIds(structure.volumes);
    const included = printed.size === 0 || printed.has(nodeId);
    items.push(
      included
        ? { value: 'exclude', label: t('section.excludeFromPrint'), ...pending, testId: testId('exclude') }
        : { value: 'include', label: t('section.includeInPrint'), ...pending, testId: testId('include') },
    );
  }
  return items;
}

/** Runs one Section Menu action on `nodeId` through the same store actions the dialogs use. */
export function runSectionAction(s: StudioStore, nodeId: number, action: SectionAction): void {
  switch (action) {
    case 'edit':
      s.setRenameNodeTarget(nodeId);
      return;
    case 'merge':
      void s.mergeNodeWithPrevious(nodeId);
      return;
    case 'startBook':
      void s.splitVolumeAtNode(nodeId);
      return;
    case 'selectBlocks':
      s.setTextSelection({ nodeId, indices: [] });
      return;
    case 'group':
      s.setGroupNodesOpen(true, nodeId);
      return;
    case 'include':
    case 'exclude':
      void s.setNodeExcluded(nodeId, action === 'exclude');
      return;
    case 'divider': {
      const node = s.activeChapter?.node_id === nodeId
        ? s.activeChapter : s.structure && findNodeSummary(s.structure.tree, nodeId);
      if (node) s.setPageDesignTarget({ kind: 'divider_page', nodeId, title: nodeDisplayTitle(node) });
      return;
    }
    case 'ungroup':
      void s.ungroupLiterary(nodeId);
  }
}

/**
 * The `⋯` menu of one chapter or container (`DA-10`): the same body on a navigator row and on
 * the paper's title slip, on desktop and phone. Its items are built when it opens and follow the
 * store only while it stays open, so a long chapter list mounts a plain trigger per row and
 * subscribes to nothing, and a menu opened during a structural write enables its items when the
 * write ends.
 */
export function SectionMenu({
  nodeId,
  title,
  surface,
  className,
  testId,
}: {
  nodeId: number;
  title: string;
  surface: SectionMenuSurface;
  className?: string;
  testId?: string;
}) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const [items, setItems] = useState<QMenuItem<SectionAction>[]>([]);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    let shown = JSON.stringify(sectionMenuItems(store.getState(), nodeId, surface, t));
    return store.subscribe((state) => {
      const next = sectionMenuItems(state, nodeId, surface, t);
      const key = JSON.stringify(next);
      if (key === shown) return;
      shown = key;
      setItems(next);
    });
  }, [open, store, nodeId, surface, t]);
  const label = t('section.menuAria', { title });
  return (
    <QMenu<SectionAction>
      items={items}
      icon={<More size={14} />}
      size="xs"
      ariaLabel={label}
      title={label}
      triggerClassName={className}
      testId={testId ?? `section-menu-${nodeId}`}
      onOpenChange={(next) => {
        if (next) setItems(sectionMenuItems(store.getState(), nodeId, surface, t));
        setOpen(next);
      }}
      onAction={(action) => runSectionAction(store.getState(), nodeId, action)}
    />
  );
}
