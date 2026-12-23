import { memo, useState } from 'react';
import type { MoveDirection, ReadableBlock, SplitChapterUnavailableReason } from '@/client/types';
import { UNAVAILABLE_REASONS } from '@/features/splitChapters/splitChaptersModel';
import { useI18n } from '@/i18n';
import { More } from '@/ui/icons';
import { QMenu, type QMenuItem } from '@/ui/QMenu';

type ParagraphRepair = 'split' | 'join';
export type RepairAction = ParagraphRepair | MoveDirection;
type Action = ParagraphRepair | 'title' | 'untitled' | 'frame' | 'keep' | 'select' | 'delete';

interface BlockActionsProps {
  nodeId: number;
  block: ReadableBlock;
  canTypeset: boolean;
  maxTitleChars: number;
  hasDrafts: boolean;
  dirty: boolean;
  busy: boolean;
  kept: boolean;
  keepBlocked: string | null;
  onOpen: () => void;
  splitTip?: string | null;
  onRepair: (action: ParagraphRepair) => void;
  onSplit: (keepBlock: boolean) => void;
  onFrame: () => void;
  onKeep: () => void;
  onSelect: () => void;
  onDelete: () => void;
}

// Headings are already kept with the text below them by the engine.
const KEEP_KINDS = new Set(['paragraph', 'preformatted', 'scene_break', 'image']);
const EMPTY_ITEMS: readonly QMenuItem<Action>[] = [];

export const BlockActions = memo(function BlockActions({
  nodeId, block, canTypeset, maxTitleChars, hasDrafts, dirty, busy, kept, keepBlocked,
  onOpen, splitTip, onRepair, onSplit, onFrame, onKeep, onSelect, onDelete,
}: BlockActionsProps) {
  const { t, formatNumber } = useI18n();
  const [menuOpen, setMenuOpen] = useState(false);
  const id = `${nodeId}-${block.index}`;
  const label = t('edit.blockActions', { index: formatNumber(block.index + 1, 0) });

  // Build menu items lazily only while open so chapters with hundreds of blocks do not allocate
  // thousands of menu-item objects and localized strings on every render.
  let items: readonly QMenuItem<Action>[] = EMPTY_ITEMS;
  if (menuOpen) {
    const built: QMenuItem<Action>[] = [];
    const reason = (why: SplitChapterUnavailableReason) =>
      why === 'title_too_long'
        ? t('edit.splitChapterTitleTooLongTip', { max: formatNumber(maxTitleChars, 0) })
        : t(UNAVAILABLE_REASONS[why]);

    const busyTip = busy ? t('edit.waitForChange') : undefined;
    const unavailable = block.split_chapter_unavailable_reason;
    const keepText =
      block.kind === 'paragraph' && block.split_can_keep_block && !block.split_retitles_chapter;
    if (canTypeset) {
      const repairTip = hasDrafts ? t('edit.finishDrafts') : busyTip;
      const draftTip = hasDrafts ? t('structure.saveDraftsFirst') : busyTip;
      if (splitTip !== undefined) built.push({
        value: 'split', label: t('edit.splitParagraph'), disabled: busy || hasDrafts || !!splitTip,
        detail: repairTip ?? splitTip ?? undefined, testId: `split-paragraph-${id}`,
      });
      if (block.can_join_previous_paragraph) built.push({
        value: 'join', label: t('edit.joinParagraph'), disabled: busy || hasDrafts,
        detail: repairTip, testId: `join-paragraph-${id}`,
      });
      if (block.can_split_chapter || unavailable) built.push({
        value: 'title',
        label: t(block.split_retitles_chapter ? 'edit.renameFromLine'
          : block.kind === 'scene_break' ? 'edit.splitChapterSceneBreakTip'
          : block.kind === 'heading' ? 'edit.splitChapterTip' : 'edit.splitUseAsTitle'),
        disabled: busy || hasDrafts || !block.can_split_chapter,
        detail: unavailable ? reason(unavailable) : draftTip,
        testId: `split-chapter-title-${id}`,
      });
      if (keepText) built.push({
        value: 'untitled', label: t('edit.splitUntitled'), disabled: busy || hasDrafts,
        detail: draftTip, testId: `split-chapter-untitled-${id}`,
      });
    }
    if (block.kind === 'image') {
      built.push({ value: 'frame', label: t('edit.frameFigure'), disabled: busy, detail: busyTip, testId: `open-image-block-${id}` });
    }
    if (KEEP_KINDS.has(block.kind)) built.push({
      value: 'keep', label: t(kept ? 'edit.releaseNext' : 'edit.keepNext'),
      disabled: busy || Boolean(keepBlocked), detail: keepBlocked ?? busyTip, testId: `keep-with-next-${id}`,
    });
    built.push(
      { value: 'select', label: t('edit.selectBlocks'), disabled: busy, detail: busyTip, testId: `select-blocks-${id}` },
      {
        value: 'delete', label: t('edit.deleteBlock'), disabled: busy || dirty,
        detail: dirty ? t('toast.deleteBlockedByDrafts') : busyTip, testId: `delete-block-${id}`,
      },
    );
    items = built;
  }

  return (
    <QMenu<Action>
      size="xs"
      icon={<More size={14} />}
      ariaLabel={label}
      title={label}
      testId={`block-actions-${id}`}
      onOpenChange={(open) => {
        setMenuOpen(open);
        if (open) onOpen();
      }}
      items={items}
      onAction={(action) => {
        switch (action) {
          case 'split': onRepair('split'); break;
          case 'join': onRepair('join'); break;
          case 'title': onSplit(false); break;
          case 'untitled': onSplit(true); break;
          case 'frame': onFrame(); break;
          case 'keep': onKeep(); break;
          case 'select': onSelect(); break;
          case 'delete': onDelete(); break;
        }
      }}
    />
  );
});
