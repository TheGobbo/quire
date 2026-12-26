import { useMemo } from 'react';
import {
  Checklist,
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
import { bulkBoilerplateIds, printedNodeIds } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QBadgedIcon, QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { RibbonFind } from './RibbonFind';
import { ribbonCmdProps } from './ribbonLabels';
import { useInFlight } from './useInFlight';

/**
 * Manuscript ribbon, the Text view's tab: book-wide commands only, in Books, Chapters, and
 * Proofing, which checks the whole text and its art. Each group holds at least two commands, as
 * the ribbon grammar asks. Actions on one chapter or container live on that object, in its
 * Section Menu and on the paper's seams.
 */
export function ManuscriptTab({ inSheet = false }: { inSheet?: boolean } = {}) {
  const { locale, t, tp } = useI18n();
  const cmdLabel = (label: string, explicitAriaLabel?: string) =>
    ribbonCmdProps(label, locale, explicitAriaLabel);
  const {
    structure,
    activeVolumeId,
    images,
    structuralBusy,
    openSplitEditor,
    setOrganizeOpen,
    excludeBoilerplate,
    canTypeset,
    canEdit,
    setProofingTool,
    openSplitChapters,
    splitHint,
    setImagesModalOpen,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    images: s.images,
    structuralBusy: s.structuralBusy,
    openSplitEditor: s.openSplitEditor,
    setOrganizeOpen: s.setOrganizeOpen,
    excludeBoilerplate: s.excludeBoilerplate,
    canTypeset: s.capabilities.can_typeset,
    canEdit: s.capabilities.can_edit_text,
    setProofingTool: s.setProofingTool,
    openSplitChapters: s.openSplitChapters,
    splitHint: Boolean(s.structure?.single_chapter_split_hint),
    setImagesModalOpen: s.setImagesModalOpen,
  }));

  const [excludePending, runExclude] = useInFlight();

  const hasProject = Boolean(structure);
  const boilerplateCount = useMemo(() => {
    const candidates = [...bulkBoilerplateIds(structure?.boilerplate_candidates ?? [])];
    const printed = printedNodeIds(structure?.volumes);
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
          icon={<QBadgedIcon icon={<Scissors />} count={0} dot={splitHint} testId="split-chapters-hint" />}
          title={splitHint ? t('tip.splitChaptersHint') : t('tip.splitChapters')}
          disabled={!canTypeset || structuralBusy}
          testId="ribbon-split-chapters"
          onClick={openSplitChapters}
          {...cmdLabel(t('chapterSplit.title'))}
        />
        <QButton
          variant="ribbon"
          icon={<FolderPlus />}
          title={t('organize.tip')}
          disabled={!canTypeset || structuralBusy}
          testId="ribbon-organize"
          onClick={() => setOrganizeOpen(true)}
          {...cmdLabel(t('organize.title'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.proofing')} disabled={!hasProject}>
        {inSheet ? (
          <QButton
            variant="ribbon"
            icon={<FindReplace />}
            title={t('tip.findReplace')}
            disabled={!hasProject}
            testId="ribbon-find-replace"
            onClick={() => setProofingTool('find')}
            {...cmdLabel(t('edit.findReplace'))}
          />
        ) : <RibbonFind />}
        <QButton
          variant="ribbon"
          icon={<SmartTypography />}
          title={t('tip.smartTypography')}
          disabled={!hasProject || !canEdit}
          testId="ribbon-smart-typography"
          onClick={() => setProofingTool('smart')}
          {...cmdLabel(t('edit.smartTypography'))}
        />
        <QButton
          variant="ribbon"
          icon={<Checklist />}
          title={t('words.hint')}
          disabled={!hasProject || !canEdit}
          testId="ribbon-review-words"
          onClick={() => setProofingTool('words')}
          {...cmdLabel(t('words.title'))}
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
