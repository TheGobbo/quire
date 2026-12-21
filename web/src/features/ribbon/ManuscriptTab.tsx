import { useMemo } from 'react';
import {
  EyeOff,
  FindReplace,
  FolderPlus,
  Image as ImageIcon,
  Scissors,
  SmartTypography,
  Split,
} from '@/ui/icons';
import { isIllustrationWarning } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { bulkBoilerplateIds } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QBadgedIcon, QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';
import { useInFlight } from './useInFlight';

/**
 * Manuscript ribbon, the Text view's tab: book-wide commands only, grouped by what they act on
 * (books, chapters, proofing, art). Actions on one chapter or container live on that object, in
 * its Section Menu and on the paper's seams. Group Chapters opens a workspace dialog that
 * `Ribbon` mounts, so a phone tab sheet can close without dropping it.
 */
export function ManuscriptTab() {
  const { locale, t, tp } = useI18n();
  const cmdLabel = (label: string, explicitAriaLabel?: string) =>
    ribbonCmdProps(label, locale, explicitAriaLabel);
  const {
    structure,
    activeVolumeId,
    images,
    structuralBusy,
    openSplitEditor,
    setGroupNodesOpen,
    excludeBoilerplate,
    canTypeset,
    editFindBarOpen,
    rightToolPanel,
    setRightToolPanel,
    openQuickFind,
    closeQuickFind,
    closeEditReview,
    openSplitChapters,
    splitHint,
    setImagesModalOpen,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    images: s.images,
    structuralBusy: s.structuralBusy,
    openSplitEditor: s.openSplitEditor,
    setGroupNodesOpen: s.setGroupNodesOpen,
    excludeBoilerplate: s.excludeBoilerplate,
    canTypeset: s.capabilities.can_typeset,
    editFindBarOpen: s.editFindBarOpen,
    rightToolPanel: s.rightToolPanel,
    setRightToolPanel: s.setRightToolPanel,
    openQuickFind: s.openQuickFind,
    closeQuickFind: s.closeQuickFind,
    closeEditReview: s.closeEditReview,
    openSplitChapters: s.openSplitChapters,
    splitHint: Boolean(s.structure?.single_chapter_split_hint),
    setImagesModalOpen: s.setImagesModalOpen,
  }));

  const [excludePending, runExclude] = useInFlight();

  const hasProject = Boolean(structure);
  const boilerplateCount = useMemo(() => {
    const candidates = [...bulkBoilerplateIds(structure?.boilerplate_candidates ?? [])];
    const printed = new Set(structure?.volumes.flatMap((v) => v.node_ids ?? []));
    if (printed.size === 0) return candidates.length;
    return candidates.filter((id) => printed.has(id)).length;
  }, [structure]);

  const activeNodeIds = useMemo(() => {
    const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
    return activeVol?.node_ids && activeVol.node_ids.length > 0 ? new Set(activeVol.node_ids) : null;
  }, [structure, activeVolumeId]);
  const lowDpiCount = useMemo(
    () => images.filter((i) => isIllustrationWarning(i, activeNodeIds)).length,
    [images, activeNodeIds],
  );
  const lowDpiText = lowDpiCount > 0 ? tp('images.warningCount', lowDpiCount) : '';
  const findActive = editFindBarOpen || rightToolPanel === 'find';
  const splitActive = rightToolPanel === 'chapters';
  // The dot points to a closed tool; once it is open, the pressed button says enough.
  const splitHintShown = splitHint && !splitActive;

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.manuscript')}
      testId="ribbon-panel-manuscript"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <QToolbarGroup label={t('ribbon.group.books')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<Split />}
          title={structuralBusy ? t('busy.splits') : t('tip.editSplits')}
          disabled={!hasProject}
          held={hasProject && structuralBusy}
          testId="ribbon-split-books"
          onClick={() => openSplitEditor()}
          {...cmdLabel(t('structure.editSplits'))}
        />
        {/* Always present, so the ribbon never reflows when the last candidate is excluded. */}
        <QButton
          variant="ribbon"
          icon={
            <QBadgedIcon
              icon={<EyeOff />}
              count={boilerplateCount}
              tone="accent"
              testId="boilerplate-count-badge"
            />
          }
          title={
            boilerplateCount > 0
              ? t('tip.excludeBoilerplate', {
                  candidates: tp('structure.boilerplateCount', boilerplateCount),
                })
              : t('tip.excludeBoilerplateNone')
          }
          disabled={boilerplateCount === 0 || structuralBusy}
          busy={excludePending}
          testId="ribbon-exclude-boilerplate"
          onClick={() => void runExclude(excludeBoilerplate)}
          {...cmdLabel(
            t('structure.excludeBoilerplate'),
            boilerplateCount > 0
              ? `${t('structure.excludeBoilerplate')} (${tp('structure.boilerplateCount', boilerplateCount)})`
              : undefined,
          )}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.chapters')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<QBadgedIcon icon={<Scissors />} count={0} dot={splitHintShown} testId="split-chapters-hint" />}
          title={splitHintShown ? t('tip.splitChaptersHint') : t('tip.splitChapters')}
          active={splitActive}
          pressed={splitActive}
          disabled={!canTypeset || structuralBusy}
          testId="ribbon-split-chapters"
          onClick={() => {
            if (splitActive) closeEditReview('close');
            else openSplitChapters();
          }}
          {...cmdLabel(t('chapterSplit.title'))}
        />
        <QButton
          variant="ribbon"
          icon={<FolderPlus />}
          title={t('tip.groupNodes')}
          disabled={!hasProject || structuralBusy}
          testId="ribbon-group-nodes"
          onClick={() => setGroupNodesOpen(true)}
          {...cmdLabel(t('structure.groupSelected'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.proofing')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<FindReplace />}
          title={t('tip.findReplace')}
          active={findActive}
          pressed={findActive}
          disabled={!hasProject}
          testId="ribbon-find-replace"
          onClick={() => {
            if (findActive) {
              closeQuickFind();
              closeEditReview('close');
            } else {
              openQuickFind();
            }
          }}
          {...cmdLabel(t('edit.findReplace'))}
        />
        <QButton
          variant="ribbon"
          icon={<SmartTypography />}
          title={t('tip.smartTypography')}
          active={rightToolPanel === 'smart'}
          pressed={rightToolPanel === 'smart'}
          disabled={!hasProject}
          testId="ribbon-smart-typography"
          onClick={() => {
            if (rightToolPanel === 'smart') {
              closeEditReview('close');
            } else {
              setRightToolPanel('smart');
            }
          }}
          {...cmdLabel(t('edit.smartTypography'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.art')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={
            <QBadgedIcon
              icon={<ImageIcon />}
              count={lowDpiCount}
              testId="images-low-dpi-badge"
            />
          }
          title={
            lowDpiCount > 0
              ? t('tip.illustrationsLowDpi', { lowDpi: lowDpiText })
              : t('tip.illustrations')
          }
          disabled={!hasProject}
          testId="ribbon-open-images"
          onClick={() => setImagesModalOpen(true)}
          {...cmdLabel(
            t('edit.openIllustrations'),
            lowDpiCount > 0 ? `${t('edit.openIllustrations')} (${lowDpiText})` : undefined,
          )}
        />
      </QToolbarGroup>
    </QToolbar>
  );
}
