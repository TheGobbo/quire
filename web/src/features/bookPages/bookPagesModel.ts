import type {
  AddedPage,
  AddedPageKind,
  AddedPagePosition,
  BookDiagnostics,
  BookPageEntry,
  BookPageKey,
  ContractBounds,
  LayoutSpec,
  NodeSummary,
  PageArtworkFit,
  PageArtworkFraming,
  PageArtworkFramingPatch,
  PreviewPageKind,
  TypographyPatch,
} from '@/client/types';
import { DEFAULT_PAGE_FRAMING } from '@/features/panels/artworkFraming';
import type { MessageKey, Translate } from '@/i18n';
import { findNodeSummary, nodeDisplayTitle } from '@/state/structureTree';
import type { PageDesignTarget } from '@/state/store/types';
import type { QSelectOption } from '@/ui';

export type BookPagesView = 'page' | 'spread';
export type BookPagesTab = 'text' | 'ornament' | 'artwork' | 'placement';

export const ADDED_PAGE_KINDS: readonly AddedPageKind[] = [
  'half_title',
  'dedication',
  'epigraph',
  'credits',
  'blank_leaf',
];

export const ADDED_KIND_TIP_KEYS: Record<AddedPageKind, MessageKey> = {
  half_title: 'pageDesign.kind.half_title.tip',
  dedication: 'pageDesign.kind.dedication.tip',
  epigraph: 'pageDesign.kind.epigraph.tip',
  credits: 'pageDesign.kind.colophon.tip',
  blank_leaf: 'pageDesign.kind.blank_leaf.tip',
};

export const MAX_RAIL_ROWS_INITIAL = 200;
export const MAX_POSITION_DIVIDERS = 100;

/** Minimum allowed artwork zoom for `fit`, read strictly from `ContractBounds.page_artwork`. */
export function pageArtworkMinZoom(
  fit: PageArtworkFit,
  bounds: ContractBounds['page_artwork'],
): number {
  return fit === 'cover' ? bounds.cover_zoom_min : bounds.zoom.min;
}

export function keyToRailId(key: BookPageKey): string {
  switch (key.kind) {
    case 'front_blanks':
      return 'front_blanks';
    case 'title_page':
      return 'title';
    case 'contents_page':
      return 'contents';
    case 'divider_page':
      return `div:${key.node_id}`;
    case 'added_page':
      return `add:${key.id}`;
    case 'end_page':
      return 'end';
    case 'trailing_blanks':
      return 'trailing_blanks';
  }
}

export function targetToRailId(target: PageDesignTarget): string {
  switch (target.kind) {
    case 'title_page':
      return 'title';
    case 'divider_page':
      return `div:${target.nodeId}`;
    case 'added_page':
      return `add:${target.id}`;
    case 'end_page':
      return 'end';
  }
}

export function railEntryToTarget(
  entry: BookPageEntry,
  returnToBookOptions?: boolean,
): PageDesignTarget | null {
  switch (entry.key.kind) {
    case 'title_page':
      return { kind: 'title_page', returnToBookOptions };
    case 'divider_page':
      return {
        kind: 'divider_page',
        nodeId: entry.key.node_id,
        title: entry.title,
        returnToBookOptions,
      };
    case 'added_page':
      return { kind: 'added_page', id: entry.key.id, returnToBookOptions };
    case 'end_page':
      return { kind: 'end_page', returnToBookOptions };
    default:
      return null;
  }
}

export function targetToPreviewPageKind(target: PageDesignTarget): PreviewPageKind {
  switch (target.kind) {
    case 'title_page':
      return 'title_page';
    case 'divider_page':
      return 'divider_page';
    case 'added_page':
      return 'added_page';
    case 'end_page':
      return 'end_page';
  }
}

/**
 * Resolves the default page opened by the Book Pages ribbon button / palette command (spec 2.2):
 * 1. Visible special page on the active compiled Spread.
 * 2. Selected literary container node in the tree.
 * 3. Title page (even when switched off).
 */
export function resolveDefaultBookPagesTarget(params: {
  canvasView: 'spread' | 'edit' | 'imposed';
  activeSpreadPage: number;
  diagnostics: BookDiagnostics | null;
  selectedNodeId: number | null;
  tree: NodeSummary[] | undefined;
}): PageDesignTarget {
  const { canvasView, activeSpreadPage, diagnostics, selectedNodeId, tree } = params;
  if (canvasView === 'spread' && diagnostics?.special_pages) {
    const pages = activeSpreadPage <= 1 ? [1] : [activeSpreadPage, activeSpreadPage + 1];
    const hit = diagnostics.special_pages.find(
      (sp) => sp.kind !== 'contents_page' && pages.includes(sp.page),
    );
    if (hit) {
      if (hit.kind === 'title_page') return { kind: 'title_page' };
      if (hit.kind === 'divider_page' && hit.node_id !== undefined) {
        return { kind: 'divider_page', nodeId: hit.node_id, title: hit.title };
      }
      if (hit.kind === 'added_page' && hit.added_page_id) {
        return { kind: 'added_page', id: hit.added_page_id };
      }
      if (hit.kind === 'end_page') return { kind: 'end_page' };
    }
  }
  if (selectedNodeId !== null && tree) {
    const node = findNodeSummary(tree, selectedNodeId);
    if (node && node.children.length > 0) {
      return { kind: 'divider_page', nodeId: node.id, title: nodeDisplayTitle(node) };
    }
  }
  return { kind: 'title_page' };
}

export function positionToOptionValue(pos: AddedPagePosition): string {
  switch (pos.slot) {
    case 'before_title':
      return 'before_title';
    case 'after_title':
      return 'after_title';
    case 'before_contents':
      return 'before_contents';
    case 'after_contents':
      return 'after_contents';
    case 'after_divider':
      return `after_divider:${pos.node_id}`;
    case 'before_end':
      return 'before_end';
  }
}

export function optionValueToPosition(value: string): AddedPagePosition {
  if (value === 'before_title') return { slot: 'before_title' };
  if (value === 'after_title') return { slot: 'after_title' };
  if (value === 'before_contents') return { slot: 'before_contents' };
  if (value === 'after_contents') return { slot: 'after_contents' };
  if (value === 'before_end') return { slot: 'before_end' };
  if (value.startsWith('after_divider:')) {
    const nodeId = Number.parseInt(value.slice('after_divider:'.length), 10);
    if (Number.isFinite(nodeId)) return { slot: 'after_divider', node_id: nodeId };
  }
  return { slot: 'after_title' };
}

/**
 * Shared legal position options for both the Add Page popover (`BookPagesRail`) and the
 * Placement tab (`BookPagesControls`), capping inline divider sections at `MAX_POSITION_DIVIDERS`.
 */
export function buildAddedPagePositionOptions(params: {
  bookPages: readonly BookPageEntry[];
  t: Translate;
  activeTarget?: PageDesignTarget;
  activeAddedPage?: AddedPage | null;
}): QSelectOption<string>[] {
  const { bookPages, t, activeTarget, activeAddedPage } = params;
  const opts: QSelectOption<string>[] = [
    { value: 'before_title', label: t('pageDesign.pos.beforeTitle') },
    { value: 'after_title', label: t('pageDesign.pos.afterTitle') },
    { value: 'before_contents', label: t('pageDesign.pos.beforeContents') },
    { value: 'after_contents', label: t('pageDesign.pos.afterContents') },
  ];
  const activeDividers = bookPages.filter(
    (r) => r.key.kind === 'divider_page' && !r.inactive_reason,
  );
  if (activeDividers.length > MAX_POSITION_DIVIDERS) {
    if (activeTarget?.kind === 'divider_page') {
      opts.push({
        value: `after_divider:${activeTarget.nodeId}`,
        label: t('pageDesign.pos.afterSelected'),
        group: t('pageDesign.pos.sections'),
      });
    }
  } else {
    for (const div of activeDividers) {
      if (div.key.kind === 'divider_page') {
        opts.push({
          value: `after_divider:${div.key.node_id}`,
          label: t('common.afterItem', { title: div.title }),
          group: t('pageDesign.pos.sections'),
        });
      }
    }
  }
  opts.push({ value: 'before_end', label: t('pageDesign.pos.beforeEnd') });
  if (activeAddedPage) {
    const currentValue = positionToOptionValue(activeAddedPage.position);
    if (!opts.some((o) => o.value === currentValue)) {
      opts.push({
        value: currentValue,
        label: t('pageDesign.pos.afterSelected'),
        group: t('pageDesign.pos.sections'),
      });
    }
  }
  return opts;
}

export function defaultPositionForTarget(
  target: PageDesignTarget,
  addedPages: readonly AddedPage[],
): AddedPagePosition {
  switch (target.kind) {
    case 'title_page':
      return { slot: 'after_title' };
    case 'divider_page':
      return { slot: 'after_divider', node_id: target.nodeId };
    case 'end_page':
      return { slot: 'before_end' };
    case 'added_page': {
      const existing = addedPages.find((p) => p.id === target.id);
      return existing ? existing.position : { slot: 'after_title' };
    }
  }
}

export function makeNewAddedPage(params: {
  id: string;
  kind: AddedPageKind;
  name: string;
  position: AddedPagePosition;
}): AddedPage {
  return {
    id: params.id,
    kind: params.kind,
    position: params.position,
    starts_on: params.kind === 'credits' ? 'next_page' : 'recto',
    name: params.name,
    heading: null,
    text: null,
    source: null,
    asset_id: null,
    framing: { ...DEFAULT_PAGE_FRAMING },
    list_in_contents: false,
    enabled: true,
  };
}

export function generateAddedPageId(
  kind: AddedPageKind,
  existing: readonly AddedPage[],
): string {
  const used = new Set(existing.map((p) => p.id));
  let seq = existing.length + 1;
  while (used.has(`${kind}-${seq}`)) seq += 1;
  return `${kind}-${seq}`;
}

export function assetForBookPageTarget(
  layout: LayoutSpec,
  target: PageDesignTarget,
): string | null {
  switch (target.kind) {
    case 'title_page':
      return layout.title_page_asset ?? null;
    case 'divider_page':
      return layout.divider_page_assets?.[String(target.nodeId)] ?? null;
    case 'end_page':
      return layout.end_page_asset ?? null;
    case 'added_page':
      return (layout.added_pages ?? []).find((p) => p.id === target.id)?.asset_id ?? null;
  }
}

/** Whether a page of this book other than `target` shows `assetId`. */
export function isArtworkOnAnotherPage(
  layout: LayoutSpec,
  target: PageDesignTarget,
  assetId: string,
): boolean {
  const uses = [
    layout.title_page_asset,
    layout.end_page_asset,
    ...Object.values(layout.divider_page_assets ?? {}),
    ...(layout.added_pages ?? []).map((page) => page.asset_id),
  ].filter((id) => id === assetId).length;
  return uses > (assetForBookPageTarget(layout, target) === assetId ? 1 : 0);
}

export function framingForBookPageTarget(
  layout: LayoutSpec,
  target: PageDesignTarget,
): PageArtworkFraming {
  switch (target.kind) {
    case 'title_page':
      return layout.title_page_framing ?? DEFAULT_PAGE_FRAMING;
    case 'divider_page':
      return layout.divider_page_framings?.[String(target.nodeId)] ?? DEFAULT_PAGE_FRAMING;
    case 'end_page':
      return layout.end_page_framing ?? DEFAULT_PAGE_FRAMING;
    case 'added_page':
      return (layout.added_pages ?? []).find((p) => p.id === target.id)?.framing ?? DEFAULT_PAGE_FRAMING;
  }
}

/**
 * Builds the `TypographyPatch` to assign or clear artwork on a target page.
 * Per Decision 24, clearing artwork leaves a switched-off page off (never toggles `include_*`).
 */
export function artworkAssignmentPatchForTarget(
  layout: LayoutSpec,
  target: PageDesignTarget,
  assetId: string | null,
  resetFraming: boolean,
): TypographyPatch {
  if (target.kind === 'title_page') {
    return {
      title_page_asset: assetId,
      ...(resetFraming ? { title_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
    };
  }
  if (target.kind === 'divider_page') {
    const key = String(target.nodeId);
    return {
      divider_page_assets: { [key]: assetId },
      ...(resetFraming ? { divider_page_framings: { [key]: { ...DEFAULT_PAGE_FRAMING } } } : {}),
    };
  }
  if (target.kind === 'end_page') {
    return {
      end_page_asset: assetId,
      ...(resetFraming ? { end_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
    };
  }
  const next = (layout.added_pages ?? []).map((p) =>
    p.id === target.id
      ? {
          ...p,
          asset_id: assetId,
          framing: resetFraming || assetId === null ? { ...DEFAULT_PAGE_FRAMING } : p.framing,
        }
      : p,
  );
  return { added_pages: next };
}

export function framingPatchForTarget(
  layout: LayoutSpec,
  target: PageDesignTarget,
  patch: PageArtworkFramingPatch,
): TypographyPatch {
  if (target.kind === 'title_page') return { title_page_framing: patch };
  if (target.kind === 'divider_page') {
    return { divider_page_framings: { [String(target.nodeId)]: patch } };
  }
  if (target.kind === 'end_page') return { end_page_framing: patch };
  const next = (layout.added_pages ?? []).map((p) =>
    p.id === target.id
      ? {
          ...p,
          framing: { ...p.framing, ...patch },
        }
      : p,
  );
  return { added_pages: next };
}

/**
 * Computes the anchor slot list in physical book order for moving an added page earlier/later.
 */
export function legalAnchorsInOrder(bookPages: readonly BookPageEntry[]): AddedPagePosition[] {
  const anchors: AddedPagePosition[] = [
    { slot: 'before_title' },
    { slot: 'after_title' },
    { slot: 'before_contents' },
    { slot: 'after_contents' },
  ];
  for (const row of bookPages) {
    if (row.key.kind === 'divider_page' && !row.inactive_reason) {
      anchors.push({ slot: 'after_divider', node_id: row.key.node_id });
    }
  }
  anchors.push({ slot: 'before_end' });
  return anchors;
}

export function canMoveAddedPage(
  addedPages: readonly AddedPage[],
  bookPages: readonly BookPageEntry[],
  id: string,
  dir: -1 | 1,
): boolean {
  const page = addedPages.find((p) => p.id === id);
  if (!page) return false;
  const posKey = positionToOptionValue(page.position);
  const sameSlot = addedPages.filter((p) => positionToOptionValue(p.position) === posKey);
  const idxInSlot = sameSlot.findIndex((p) => p.id === id);
  if (dir === -1 && idxInSlot > 0) return true;
  if (dir === 1 && idxInSlot < sameSlot.length - 1) return true;
  const anchors = legalAnchorsInOrder(bookPages);
  const anchorIdx = anchors.findIndex((a) => positionToOptionValue(a) === posKey);
  if (anchorIdx < 0) return false;
  const nextAnchorIdx = anchorIdx + dir;
  return nextAnchorIdx >= 0 && nextAnchorIdx < anchors.length;
}

export function moveAddedPage(
  addedPages: readonly AddedPage[],
  bookPages: readonly BookPageEntry[],
  id: string,
  dir: -1 | 1,
): AddedPage[] | null {
  const idx = addedPages.findIndex((p) => p.id === id);
  if (idx < 0) return null;
  const page = addedPages[idx];
  const posKey = positionToOptionValue(page.position);
  const sameSlotIndices = addedPages
    .map((p, i) => ({ p, i }))
    .filter((x) => positionToOptionValue(x.p.position) === posKey)
    .map((x) => x.i);
  const posInSlot = sameSlotIndices.indexOf(idx);

  if (dir === -1 && posInSlot > 0) {
    const swapWith = sameSlotIndices[posInSlot - 1];
    const next = [...addedPages];
    [next[swapWith], next[idx]] = [next[idx], next[swapWith]];
    return next;
  }
  if (dir === 1 && posInSlot < sameSlotIndices.length - 1) {
    const swapWith = sameSlotIndices[posInSlot + 1];
    const next = [...addedPages];
    [next[swapWith], next[idx]] = [next[idx], next[swapWith]];
    return next;
  }

  const anchors = legalAnchorsInOrder(bookPages);
  const anchorIdx = anchors.findIndex((a) => positionToOptionValue(a) === posKey);
  const nextAnchorIdx = anchorIdx + dir;
  if (anchorIdx < 0 || nextAnchorIdx < 0 || nextAnchorIdx >= anchors.length) return null;

  const updated: AddedPage = { ...page, position: anchors[nextAnchorIdx] };
  const without = addedPages.filter((p) => p.id !== id);
  // Insert at the end of the previous anchor when moving earlier, or start of next anchor when moving later.
  const nextKey = positionToOptionValue(updated.position);
  if (dir === 1) {
    const firstIdx = without.findIndex((p) => positionToOptionValue(p.position) === nextKey);
    if (firstIdx >= 0) {
      without.splice(firstIdx, 0, updated);
      return without;
    }
  }
  without.push(updated);
  return without;
}

/**
 * Resolves the fallback text printed on an untitled Half-Title added page: the book title when
 * non-empty, falling back to the added page's name. Matches `emit_added_page` in core.
 */
export function halfTitleFallbackText(bookTitle: string, pageName: string): string {
  return bookTitle.trim() || pageName.trim();
}

/**
 * Resolves the exact text printed on a Half-Title added page (`heading` -> `text` -> `bookTitle`
 * -> `name`), matching `emit_added_page` in `crates/quire-core/src/typeset/markup/mod.rs`.
 */
export function halfTitlePrintedText(
  page: Pick<AddedPage, 'heading' | 'text' | 'name'>,
  bookTitle: string,
): string {
  return (
    page.heading?.trim() ||
    page.text?.trim() ||
    halfTitleFallbackText(bookTitle, page.name)
  );
}

/**
 * Whether a divider page stacks a second part with its title (the rule, or an ornament above or
 * below), so `divider_ornament_gap_mm` has space to set.
 * // mirrors crates/quire-core/src/typeset/markup/title_stack.rs (title_stack)
 */
export function dividerStackHasGap(
  layout: Pick<
    LayoutSpec,
    'divider_show_rule' | 'divider_ornament_asset' | 'divider_ornament_position'
  >,
): boolean {
  return (
    layout.divider_show_rule ||
    (Boolean(layout.divider_ornament_asset) && layout.divider_ornament_position !== 'behind')
  );
}

export function uploadedArtworkAssetId(filename: string, target: PageDesignTarget): string {
  const stem = filename
    .replace(/\.[^.]+$/, '')
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40);
  const prefix =
    target.kind === 'title_page'
      ? 'title'
      : target.kind === 'end_page'
        ? 'end'
        : target.kind === 'added_page'
          ? 'page'
          : `divider-${target.nodeId}`;
  return `${prefix}-${stem || 'artwork'}`;
}
