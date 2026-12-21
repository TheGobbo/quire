import type { ChapterView } from '@/client/types';
import { useI18n } from '@/i18n';
import { nodeDisplayTitle } from '@/state/structureTree';
import { useStudioSelector } from '@/state/studioStore';
import { QButton } from '@/ui';
import { ChevronLeft, ChevronRight } from '@/ui/icons';

export function ChapterStepper({ chapter }: { chapter: ChapterView }) {
  const { t, formatNumber } = useI18n();
  const selectNode = useStudioSelector((s) => s.selectNode);
  const { chapter_position: position, total_chapters: total } = chapter;
  const button = (previous: boolean) => {
    const neighbor = previous ? chapter.prev_neighbor : chapter.next_neighbor;
    const label = t(previous ? 'edit.previousChapter' : 'edit.nextChapter');
    return (
      <QButton
        variant="ghost"
        size="xs"
        icon={previous ? <ChevronLeft /> : <ChevronRight />}
        disabled={!neighbor}
        testId={previous ? 'text-prev-chapter' : 'text-next-chapter'}
        ariaLabel={label}
        title={neighbor ? t('seam.openChapter', { title: nodeDisplayTitle(neighbor) }) : label}
        onClick={() => neighbor && void selectNode(neighbor.node_id)}
      />
    );
  };
  return (
    <>
      {button(true)}
      <span data-testid="text-chapter-position">
        {position && total
          ? t('edit.chapterPosition', { current: formatNumber(position, 0), total: formatNumber(total, 0) })
          : t('structure.kind.chapter')}
      </span>
      {button(false)}
    </>
  );
}
