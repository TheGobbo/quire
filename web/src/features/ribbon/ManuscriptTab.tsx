import { useMemo } from 'react';
import {
  BookMarked,
  EyeOff,
  FindReplace,
  FolderMinus,
  FolderPlus,
  Image as ImageIcon,
  Merge,
  Pencil,
  Scissors,
  SmartTypography,
  Split,
} from '@/ui/icons';
import { isIllustrationWarning } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { bulkBoilerplateIds, chapterLocation, findNodeSummary } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QBadgedIcon, QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';
import type { StructureDialogActions } from './StructureDialogs';
import { useInFlight } from './useInFlight';

/**
 * Manuscript ribbon, the Text view's tab: how the text splits into printed books, how chapters
 * group into parts, and the text tools. Group and Rename open dialogs that `Ribbon` mounts, so a
 * phone tab sheet can close without dropping them.
 */
export function ManuscriptTab({ dialogController }: { dialogController: StructureDialogActions }) {
  const { locale, t, tp } = useI18n();
  const cmdLabel = (label: string, explicitAriaLabel?: string) =>
    ribbonCmdProps(label, locale, explicitAriaLabel);
  const {
    structure,
    activeVolumeId,
    images,
    canSplitVolumes,
    structuralBusy,
    selectedNodeId,
    splitVolumeAtNode,
    openSplitEditor,
    ungroupLiterary,
    excludeBoilerplate,
    canTypeset,
    hasTextDrafts,
    mergeNodeWithPrevious,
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
    canSplitVolumes: s.capabilities.can_split_volumes,
    structuralBusy: s.structuralBusy,
    selectedNodeId: s.selectedNodeId,
    splitVolumeAtNode: s.splitVolumeAtNode,
    openSplitEditor: s.openSplitEditor,
    ungroupLiterary: s.ungroupLiterary,
    excludeBoilerplate: s.excludeBoilerplate,
    canTypeset: s.capabilities.can_typeset,
    hasTextDrafts: Object.keys(s.textDrafts).length > 0,
    mergeNodeWithPrevious: s.mergeNodeWithPrevious,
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

  const { openGroup, openRename } = dialogController;

  const [splitPending, runSplit] = useInFlight();
  const [ungroupPending, runUngroup] = useInFlight();
  const [excludePending, runExclude] = useInFlight();
  const [mergePending, runMerge] = useInFlight();

  const hasProject = Boolean(structure);
  const selectedNode = useMemo(
    () => (structure ? findNodeSummary(structure.tree, selectedNodeId) : null),
    [structure, selectedNodeId],
  );
  const isSelectedContainer = Boolean(selectedNode && selectedNode.children.length > 0);
  const canMerge = Boolean(canTypeset && selectedNode?.can_merge_with_previous);
  const mergeTip = !canMerge
    ? t('tip.mergePreviousUnavailable')
    : hasTextDrafts
      ? t('structure.saveDraftsFirst')
      : t('tip.mergePrevious');
  const volumeIndexByNode = useMemo(() => {
    const map = new Map<number, number>();
    for (const v of structure?.volumes ?? []) {
      const ids = v.node_ids ?? [];
      for (let i = 0; i < ids.length; i += 1) {
        const prev = map.get(ids[i]);
        if (prev === undefined || i > prev) {
          map.set(ids[i], i);
        }
      }
    }
    return map;
  }, [structure]);

  const boilerplateCount = useMemo(() => {
    const candidates = [...bulkBoilerplateIds(structure?.boilerplate_candidates ?? [])];
    if (volumeIndexByNode.size === 0) return candidates.length;
    return candidates.filter((id) => volumeIndexByNode.has(id)).length;
  }, [structure, volumeIndexByNode]);

  // A chapter that already opens its book has nothing to split.
  const canSplitHere = useMemo(() => {
    if (!structure || selectedNodeId === null || !canSplitVolumes) return false;
    const directPos = volumeIndexByNode.get(selectedNodeId);
    if (directPos !== undefined) return directPos > 0;
    // Outside the loaded tree window: let the store load the full tree and decide.
    if (!selectedNode) return structure.tree_truncated;
    const leafPos = volumeIndexByNode.get(chapterLocation(structure, selectedNodeId).leafId);
    return leafPos !== undefined && leafPos > 0;
  }, [structure, selectedNodeId, selectedNode, canSplitVolumes, volumeIndexByNode]);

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
      <QToolbarGroup label={t('structure.group.splits')} disabled={!hasProject}>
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
        <QButton
          variant="ribbon"
          icon={<BookMarked />}
          title={t('tip.splitHere')}
          disabled={!canSplitHere || structuralBusy}
          busy={splitPending}
          testId="ribbon-split-here"
          onClick={() => {
            if (selectedNodeId !== null) void runSplit(() => splitVolumeAtNode(selectedNodeId));
          }}
          {...cmdLabel(t('structure.splitAtCurrent'))}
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

      <QToolbarGroup label={t('structure.group.literary')} disabled={!hasProject}>
        <QButton
          variant="ribbon"
          icon={<FolderPlus />}
          title={t('tip.groupNodes')}
          disabled={!hasProject || structuralBusy}
          testId="ribbon-group-nodes"
          onClick={openGroup}
          {...cmdLabel(t('structure.groupSelected'))}
        />
        <QButton
          variant="ribbon"
          icon={<FolderMinus />}
          title={t('tip.ungroupNode')}
          disabled={!isSelectedContainer || structuralBusy}
          busy={ungroupPending}
          testId="ribbon-ungroup-node"
          onClick={() => {
            if (selectedNodeId !== null) void runUngroup(() => ungroupLiterary(selectedNodeId));
          }}
          {...cmdLabel(t('structure.ungroupSelected'))}
        />
        <QButton
          variant="ribbon"
          icon={<Merge />}
          title={mergeTip}
          disabled={!canMerge || hasTextDrafts || structuralBusy}
          busy={mergePending}
          testId="ribbon-merge-previous"
          onClick={() => {
            if (selectedNodeId !== null) {
              void runMerge(() => mergeNodeWithPrevious(selectedNodeId));
            }
          }}
          {...cmdLabel(t('structure.mergePrevious'))}
        />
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
          icon={<Pencil />}
          title={t('tip.renameNode')}
          disabled={!selectedNode || structuralBusy}
          testId="ribbon-rename-node"
          onClick={() => {
            if (selectedNode) openRename();
          }}
          {...cmdLabel(t('structure.renameTitle'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('edit.group.text')} disabled={!hasProject}>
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
