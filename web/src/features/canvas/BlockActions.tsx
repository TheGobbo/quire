import type { MoveDirection, ReadableBlock, SplitChapterUnavailableReason } from '@/client/types';
import { UNAVAILABLE_REASONS } from '@/features/splitChapters/splitChaptersModel';
import { useI18n } from '@/i18n';
import { More } from '@/ui/icons';
import { QMenu, type QMenuItem } from '@/ui/QMenu';

export type RepairAction = 'split' | 'join' | MoveDirection;
type Action = RepairAction | 'title' | 'untitled' | 'frame' | 'keep' | 'select' | 'delete';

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
  onRepair: (action: RepairAction) => void;
  onSplit: (keepBlock: boolean) => void;
  onFrame: () => void;
  onKeep: () => void;
  onSelect: () => void;
  onDelete: () => void;
}

// Headings are already kept with the text below them by the engine.
const KEEP_KINDS = new Set(['paragraph', 'preformatted', 'scene_break', 'image']);

export function BlockActions({
  nodeId, block, canTypeset, maxTitleChars, hasDrafts, dirty, busy, kept, keepBlocked,
  onOpen, splitTip, onRepair, onSplit, onFrame, onKeep, onSelect, onDelete,
}: BlockActionsProps) {
  const { t, formatNumber } = useI18n();
  const id = `${nodeId}-${block.index}`;
  const label = t('edit.blockActions', { index: formatNumber(block.index + 1, 0) });
  const items: QMenuItem<Action>[] = [];
  const reason = (why: SplitChapterUnavailableReason) =>
    why === 'title_too_long'
      ? t('edit.splitChapterTitleTooLongTip', { max: formatNumber(maxTitleChars, 0) })
      : t(UNAVAILABLE_REASONS[why]);

  const unavailable = block.split_chapter_unavailable_reason;
  const keepText = block.kind === 'paragraph' && block.split_can_keep_block && !block.split_retitles_chapter;
  if (canTypeset) {
    const draftTip = hasDrafts ? t('structure.saveDraftsFirst') : undefined;
    if (splitTip !== undefined) items.push({
      value: 'split', label: t('edit.splitParagraph'), disabled: busy || hasDrafts || !!splitTip,
      detail: draftTip ?? splitTip ?? undefined, testId: `split-paragraph-${id}`,
    });
    if (block.can_join_previous_paragraph) items.push({
      value: 'join', label: t('edit.joinParagraph'), disabled: busy || hasDrafts,
      detail: draftTip, testId: `join-paragraph-${id}`,
    });
    if (block.can_split_chapter || unavailable) items.push({
      value: 'title',
      label: t(block.split_retitles_chapter ? 'edit.renameFromLine'
        : block.kind === 'scene_break' ? 'edit.splitChapterSceneBreakTip'
        : block.kind === 'heading' ? 'edit.splitChapterTip' : 'edit.splitUseAsTitle'),
      disabled: busy || hasDrafts || !block.can_split_chapter,
      detail: unavailable ? reason(unavailable) : draftTip,
      testId: `split-chapter-title-${id}`,
    });
    if (keepText) items.push({
      value: 'untitled', label: t('edit.splitUntitled'), disabled: busy || hasDrafts,
      detail: draftTip, testId: `split-chapter-untitled-${id}`,
    });
  }
  if (block.kind === 'image') {
    items.push({ value: 'frame', label: t('edit.frameFigure'), disabled: busy, testId: `open-image-block-${id}` });
    if (canTypeset) {
      const detail = hasDrafts ? t('structure.saveDraftsFirst') : undefined;
      items.push(
        { value: 'up', label: t('edit.moveImageUp'), disabled: busy || hasDrafts || !block.can_move_figure_up,
          detail, testId: `move-image-up-${id}` },
        { value: 'down', label: t('edit.moveImageDown'), disabled: busy || hasDrafts || !block.can_move_figure_down,
          detail, testId: `move-image-down-${id}` },
      );
    }
  }
  if (KEEP_KINDS.has(block.kind)) items.push({
    value: 'keep', label: t(kept ? 'edit.releaseNext' : 'edit.keepNext'),
    disabled: busy || Boolean(keepBlocked), detail: keepBlocked ?? undefined, testId: `keep-with-next-${id}`,
  });
  items.push(
    { value: 'select', label: t('edit.selectBlocks'), disabled: busy, testId: `select-blocks-${id}` },
    {
      value: 'delete', label: t('edit.deleteBlock'), disabled: busy || dirty,
      detail: dirty ? t('toast.deleteBlockedByDrafts') : undefined, testId: `delete-block-${id}`,
    },
  );
  const actions = {
    split: () => onRepair('split'), join: () => onRepair('join'),
    up: () => onRepair('up'), down: () => onRepair('down'),
    title: () => onSplit(false), untitled: () => onSplit(true),
    frame: onFrame, keep: onKeep, select: onSelect, delete: onDelete,
  };
  return (
    <QMenu<Action>
      size="xs"
      icon={<More size={14} />}
      ariaLabel={label}
      title={label}
      testId={`block-actions-${id}`}
      onOpenChange={(open) => { if (open) onOpen(); }}
      items={items}
      onAction={(action) => actions[action]()}
    />
  );
}
