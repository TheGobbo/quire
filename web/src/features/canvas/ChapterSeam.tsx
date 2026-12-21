import type { ReactNode } from 'react';
import type { ChapterNeighbor, ChapterSeamKind } from '@/client/types';
import { useInFlight } from '@/features/ribbon/useInFlight';
import { type MessageKey, useI18n } from '@/i18n';
import { nodeDisplayTitle } from '@/state/structureTree';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { ChevronRight, ChevronUp } from '@/ui/icons';
import styles from './ChapterSeam.module.css';

/** A chapter seam names its boundary only when it crosses more than one chapter. */
const BOUNDARY_KEYS: Record<ChapterSeamKind, MessageKey | null> = {
  chapter: null,
  part: 'seam.partBoundary',
  book: 'seam.bookBoundary',
};

/**
 * The neighbor's text nearest the seam, dimmed like the edge of the page beside this one. It is
 * read-only: pressing it opens that chapter.
 */
function SeamFringe({ neighbor, testId }: { neighbor: ChapterNeighbor; testId: string }) {
  const { t } = useI18n();
  const selectNode = useStudioSelector((s) => s.selectNode);
  return (
    <button
      type="button"
      className={styles.fringe}
      aria-label={t('seam.openChapter', { title: nodeDisplayTitle(neighbor) })}
      data-testid={testId}
      onClick={() => void selectNode(neighbor.node_id)}
    >
      <span className={styles.fringeText} data-q-user-text="">
        {neighbor.excerpt}
      </span>
    </button>
  );
}

/** The rule between two chapters, drawn by how much of the book it crosses. */
function SeamRule({ kind, label, children }: { kind: ChapterSeamKind; label: string; children?: ReactNode }) {
  const { t } = useI18n();
  const boundary = BOUNDARY_KEYS[kind];
  return (
    <div className={styles.rule}>
      <span className={styles.label} title={label}>
        {label}
      </span>
      {boundary && <span className={styles.boundary}>{t(boundary)}</span>}
      {children}
    </div>
  );
}

/**
 * Where the shown chapter meets the one before it: the previous chapter's last words, the seam,
 * and Merge Up when the core allows it (`can_merge_up`).
 */
export function ChapterSeamTop({ chapterId, neighbor }: { chapterId: number; neighbor: ChapterNeighbor }) {
  const { t } = useI18n();
  const { mergeNodeWithPrevious, structuralBusy, hasDrafts } = useStudioShallow((s) => ({
    mergeNodeWithPrevious: s.mergeNodeWithPrevious,
    structuralBusy: s.structuralBusy,
    hasDrafts: Object.keys(s.textDrafts).length > 0,
  }));
  const [merging, runMerge] = useInFlight();
  return (
    <div className={styles.seam} data-testid="seam-top" data-seam-kind={neighbor.seam_kind}>
      {neighbor.excerpt && <SeamFringe neighbor={neighbor} testId="seam-top-fringe" />}
      <SeamRule kind={neighbor.seam_kind} label={t('seam.after', { title: nodeDisplayTitle(neighbor) })}>
        {neighbor.can_merge_up && (
          // Pointing at Merge Up tints both sides of the seam: the text that would join.
          <span className={styles.action} data-seam-merge="">
            <QButton
              variant="ghost"
              size="xs"
              icon={<ChevronUp size={13} />}
              disabled={hasDrafts}
              busy={merging}
              held={structuralBusy && !merging}
              title={hasDrafts ? t('structure.saveDraftsFirst') : t('tip.mergePrevious')}
              testId="seam-merge-up"
              onClick={() => runMerge(() => mergeNodeWithPrevious(chapterId))}
            >
              {t('structure.mergePrevious')}
            </QButton>
          </span>
        )}
      </SeamRule>
    </div>
  );
}

/** Where the shown chapter meets the next one: the seam, Open, and the next chapter's first words. */
export function ChapterSeamBottom({ neighbor }: { neighbor: ChapterNeighbor }) {
  const { t } = useI18n();
  const selectNode = useStudioSelector((s) => s.selectNode);
  return (
    <div className={styles.seam} data-testid="seam-bottom" data-seam-kind={neighbor.seam_kind}>
      <SeamRule kind={neighbor.seam_kind} label={t('seam.next', { title: nodeDisplayTitle(neighbor) })}>
        <span className={styles.action}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<ChevronRight size={13} />}
            testId="seam-open-next"
            onClick={() => void selectNode(neighbor.node_id)}
          >
            {t('common.open')}
          </QButton>
        </span>
      </SeamRule>
      {neighbor.excerpt && <SeamFringe neighbor={neighbor} testId="seam-bottom-fringe" />}
    </div>
  );
}
