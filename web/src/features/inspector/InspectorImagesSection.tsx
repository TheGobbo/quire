import { useMemo } from 'react';
import type { ImageDiagnostic } from '@/client/types';
import { assetLabels, pickIllustrationTargetNodeId } from '@/features/panels/assetNames';
import { imageRoleLabel, imageWarningHint } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import {
  type InspectorPeekItem,
  type PageDesignTarget,
  useStudioSelector,
  useStudioStoreApi,
} from '@/state/studioStore';
import { filenameEdges, QBadge, QButton } from '@/ui';
import { Fleuron, Image as ImageIcon, PageFrame, SlidersHorizontal } from '@/ui/icons';
import { CappedSectionList, InspectorRow } from './InspectorRow';
import styles from './Inspector.module.css';

interface InspectorImagesProps {
  warnings: readonly ImageDiagnostic[];
  activePage: number | null;
  revealedRow?: number;
  chapterTitles: ReadonlyMap<number, string>;
  activeNodes: ReadonlySet<number>;
  resetKey: string;
  onTuneChapter: (nodeId: number) => void;
  onPeek?: (items: InspectorPeekItem[], index: number) => void;
}

export function InspectorImagesSection({
  warnings, activePage, revealedRow, chapterTitles, activeNodes, resetKey, onTuneChapter, onPeek,
}: InspectorImagesProps) {
  const { t, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const pages = useStudioSelector((s) => s.volumeSettings?.book_pages);
  const widthMin = useStudioSelector((s) => (s.volumeSettings?.bounds ?? s.structure?.bounds)?.image.width_percent.min);
  const labels = useMemo(() => assetLabels(warnings), [warnings]);
  const edges = useMemo(() => filenameEdges([...labels.values()]), [labels]);
  const placedTitles = useMemo(() => {
    const titles = new Map<string, string>();
    for (const { key, title } of pages ?? []) {
      if (key.kind === 'added_page') titles.set(key.id, title);
      if (key.kind === 'divider_page') titles.set(`divider:${key.node_id}`, title);
    }
    return titles;
  }, [pages]);

  const chapterOf = (image: ImageDiagnostic) => image.role === 'illustration'
    ? pickIllustrationTargetNodeId(image, activeNodes) ?? undefined
    : image.node_id ?? undefined;

  const blockOf = (image: ImageDiagnostic) =>
    image.occurrences?.find((o) => o.occurrence_key === image.occurrence_key)?.block_index;
  const showPage = (page: number, row: number) => {
    const target = warnings[row];
    store.getState().jumpToSpreadPage(page, chapterOf(target), blockOf(target));
    if (!onPeek) return;
    // Chapters can share a printed page, and several illustrations can share a chapter.
    const items: InspectorPeekItem[] = [];
    for (const [index, image] of warnings.entries()) {
      if (image.page == null) continue;
      items.push({
        kind: 'spread', row: index, page: image.page, nodeId: chapterOf(image), blockIndex: blockOf(image),
      });
    }
    onPeek(items, items.findIndex((item) => item.row === row));
  };

  // Book Options and Book Pages belong to Design, the tab they open from everywhere else.
  const openBookPages = (target: PageDesignTarget) => {
    const state = store.getState();
    state.setRibbonTab('design');
    state.setPageDesignTarget(target);
  };
  const openOption = (control: string, label: string) => {
    const state = store.getState();
    state.setRibbonTab('design');
    state.setBookOptionsOpen(true);
    state.pulseSpotlight(`[data-testid="${control}"]`, label);
  };

  function actionFor(image: ImageDiagnostic, location: string) {
    const { role, node_id: nodeId, added_page_id: id } = image;
    const artwork = (target: PageDesignTarget) => ({
      icon: <PageFrame size={13} />,
      label: `${t('pageDesign.dialogTitle')} · ${t('pageDesign.tabArtwork')}`,
      run: () => openBookPages({ ...target, openTab: 'artwork' }),
    });
    const pageOf = (target: PageDesignTarget) => ({
      icon: <Fleuron size={13} />,
      label: t('pageDesign.dialogTitle'),
      run: () => openBookPages(target),
    });
    // Every divider that prints its title carries the ornament: the first one shows it.
    const dividerOrnament = () => {
      for (const { key, title, enabled, inactive_reason, ...page } of pages ?? []) {
        if (key.kind !== 'divider_page' || !enabled || inactive_reason) continue;
        if (page.has_artwork && !page.artwork_fallback) continue;
        const { kind, node_id } = key;
        return {
          icon: <Fleuron size={13} />,
          label: `${t('pageDesign.dialogTitle')} · ${t('pageDesign.tabOrnament')}`,
          run: () => openBookPages({ kind, nodeId: node_id, title, openTab: 'ornament' }),
        };
      }
      return null;
    };
    const option = (control: string) => ({
      icon: role === 'drop_cap' ? <SlidersHorizontal size={13} /> : <Fleuron size={13} />,
      label: `${t('typeset.bookOptions')} · ${location}`,
      run: () => openOption(control, location),
    });
    switch (role) {
      case 'title_page':
      case 'end_page':
        return artwork({ kind: role });
      case 'divider_page':
        return nodeId == null ? null : artwork({ kind: role, nodeId, title: location });
      case 'added_page':
        return id ? artwork({ kind: role, id }) : null;
      case 'chapter_heading_ornament':
        return option('select-heading-ornament');
      case 'title_page_ornament':
        return pageOf({ kind: 'title_page' });
      case 'divider_ornament':
        return dividerOrnament();
      case 'end_page_ornament':
        return pageOf({ kind: 'end_page' });
      case 'scene_break':
        return option('select-scene-break-ornament');
      case 'drop_cap':
        return nodeId == null ? option('select-drop-cap') : {
          icon: <SlidersHorizontal size={13} />,
          label: t('inspector.overrideTune'),
          run: () => onTuneChapter(nodeId),
        };
      case 'illustration':
        return {
          icon: <ImageIcon size={13} />,
          label: t('images.openGallery'),
          run: () => store.getState().setImagesModalOpen(true, image.asset_id),
        };
    }
  }

  return (
    <CappedSectionList
      items={warnings}
      activeIndex={revealedRow ?? (activePage === null ? -1 : warnings.findIndex((i) => i.page === activePage))}
      resetKey={resetKey}
      showMoreTestId="inspector-images-show-more"
      renderRow={(image, row) => {
        const { role, page, asset_id: assetId, added_page_id: addedId } = image;
        const node = role === 'illustration' ? chapterOf(image) : null;
        const location =
          (node != null ? chapterTitles.get(node) : placedTitles.get(addedId ?? `divider:${image.node_id}`)) ||
          imageRoleLabel(role, t) || '';
        const action = actionFor(image, location);
        const displayName = labels.get(assetId)!;
        const reference = [page && t('canvas.pageNum', { page: formatNumber(page, 0) }), location]
          .filter(Boolean).join(' · ');
        const dpi = image.effective_dpi != null
          ? t('images.dpiValue', { dpi: Math.floor(image.effective_dpi) })
          : t(image.raster_overflow ? 'images.statusTooLarge' : 'images.unreadable');
        return (
          <InspectorRow
            key={JSON.stringify([role, image.node_id, addedId, assetId])}
            title={displayName}
            capitalizeTitle={displayName !== (image.export_name ?? assetId)}
            filenameEdges={edges}
            current={page != null && page === activePage}
            outcomeSlot={
              <QBadge
                tone={image.severity === 'critical' ? 'danger' : 'warn'}
                focusable
                title={imageWarningHint(image, t, { widthMin, formatNumber }) ?? undefined}
              >
                {dpi}
              </QBadge>
            }
            meta={page || node != null ? (
              <button
                type="button"
                className={styles.rowLink}
                data-testid="inspector-image-page"
                data-inspector-row={row}
                data-inspector-page={page ?? undefined}
                data-q-tip={`${t('images.showInSpread')} · ${reference}`}
                aria-label={`${reference} (${assetId})`}
                onClick={() => {
                  if (page) return showPage(page, row);
                  const state = store.getState();
                  if (onPeek) state.setInspectorOpen(false);
                  void state.showImageInView(assetId, 'spread', node, image.occurrence_key);
                }}
              >
                <span className={styles.imageLocation}>{reference || t('images.showInSpread')}</span>
              </button>
            ) : <span className={styles.imageLocation} data-q-tip={location}>{location}</span>}
            actions={action && (
              <QButton
                variant="ghost"
                size="xs"
                icon={action.icon}
                ariaLabel={`${action.label} · ${displayName} · ${reference}`}
                title={action.label}
                onClick={action.run}
              />
            )}
          />
        );
      }}
    />
  );
}
