import type {
  ImageDiagnostic,
  LayoutSpec,
  NodeSummary,
  PageArtworkFraming,
  PageArtworkFramingPatch,
  TypographyPatch,
} from '@/client/types';
import type { PageDesignTarget } from '@/state/studioStore';
import { DEFAULT_PAGE_FRAMING } from './artworkFraming';
import { shortAssetName } from './assetNames';

/** Every node with children, in tree order: each one gets a divider page. */
export function collectContainerNodes(nodes: NodeSummary[], out: NodeSummary[] = []): NodeSummary[] {
  for (const n of nodes) {
    if (n.children.length > 0) {
      out.push(n);
      collectContainerNodes(n.children, out);
    }
  }
  return out;
}

/** The slot select's value for a target: `title`, `end`, or `div:<nodeId>`. */
export function slotKeyForTarget(target: PageDesignTarget): string {
  if (target.kind === 'title_page') return 'title';
  if (target.kind === 'end_page') return 'end';
  return `div:${target.nodeId}`;
}

/** The target a slot select value names, or null when its divider container is gone. */
export function targetForSlotKey(
  slotKey: string,
  containers: NodeSummary[],
  returnToBookOptions: boolean | undefined,
): PageDesignTarget | null {
  if (slotKey === 'title') return { kind: 'title_page', returnToBookOptions };
  if (slotKey === 'end') return { kind: 'end_page', returnToBookOptions };
  if (!slotKey.startsWith('div:')) return null;
  const nodeId = Number(slotKey.slice(4));
  const found = containers.find((c) => c.id === nodeId);
  if (!found) return null;
  return { kind: 'divider_page', nodeId: found.id, title: found.title, returnToBookOptions };
}

export function assetForTarget(layout: LayoutSpec, target: PageDesignTarget): string | null {
  if (target.kind === 'title_page') return layout.title_page_asset ?? null;
  if (target.kind === 'end_page') return layout.end_page_asset ?? null;
  return layout.divider_page_assets?.[String(target.nodeId)] ?? null;
}

export function framingForTarget(layout: LayoutSpec, target: PageDesignTarget): PageArtworkFraming {
  if (target.kind === 'title_page') {
    return layout.title_page_framing ?? DEFAULT_PAGE_FRAMING;
  }
  if (target.kind === 'end_page') {
    return layout.end_page_framing ?? DEFAULT_PAGE_FRAMING;
  }
  return layout.divider_page_framings?.[String(target.nodeId)] ?? DEFAULT_PAGE_FRAMING;
}

export function framingTypographyPatch(
  target: PageDesignTarget,
  patch: PageArtworkFramingPatch,
): TypographyPatch {
  if (target.kind === 'title_page') {
    return { title_page_framing: patch };
  }
  if (target.kind === 'end_page') {
    return { end_page_framing: patch };
  }
  return { divider_page_framings: { [String(target.nodeId)]: patch } };
}

/**
 * The patch that assigns (or with null, clears) a target's artwork. Assigning to the title or end
 * page also turns that page on. `resetFraming` restores the default framing for new artwork.
 */
export function artworkAssignmentPatch(
  target: PageDesignTarget,
  assetId: string | null,
  resetFraming: boolean,
): TypographyPatch {
  if (target.kind === 'title_page') {
    return {
      include_title_page: true,
      title_page_asset: assetId,
      ...(resetFraming ? { title_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
    };
  }
  if (target.kind === 'end_page') {
    return {
      include_end_page: true,
      end_page_asset: assetId,
      ...(resetFraming ? { end_page_framing: { ...DEFAULT_PAGE_FRAMING } } : {}),
    };
  }
  const nodeKey = String(target.nodeId);
  return {
    divider_page_assets: { [nodeKey]: assetId },
    ...(resetFraming ? { divider_page_framings: { [nodeKey]: { ...DEFAULT_PAGE_FRAMING } } } : {}),
  };
}

/** The `pages` asset id for an uploaded file: its sanitized stem, else the target's slot name. */
export function uploadedArtworkAssetId(fileName: string, target: PageDesignTarget): string {
  const stem = fileName
    .replace(/\.[^.]+$/, '')
    .replace(/[^a-zA-Z0-9_-]/g, '-')
    .replace(/^-+/, '')
    .slice(0, 64);
  const prefix =
    target.kind === 'title_page'
      ? 'title'
      : target.kind === 'end_page'
        ? 'end'
        : `divider-${target.nodeId}`;
  return stem ? `page-${stem}` : `page-${prefix}`;
}

/** A book image's picker label: its short name, plus the start of its caption when it has one. */
export function bookImageLabel(img: ImageDiagnostic): string {
  const name = shortAssetName(img.asset_id);
  const cap = (img.caption_override ?? img.source_caption ?? '').trim();
  if (!cap) return name;
  const snippet = cap.length > 40 ? `${cap.slice(0, 39).trimEnd()}…` : cap;
  return `${name} · ${snippet}`;
}

/**
 * Saved page artwork the picker lists after the book's own images: every saved asset that is not
 * also a book image. An assigned asset that neither list holds stays selectable here.
 */
export function savedArtworkChoices(
  images: ImageDiagnostic[],
  savedPageAssets: string[],
  currentAssetId: string | null,
): string[] {
  const bookImageIdSet = new Set(images.map((img) => img.asset_id));
  const savedPages = savedPageAssets.filter((id) => !bookImageIdSet.has(id));
  const listed = new Set([...bookImageIdSet, ...savedPages]);
  return currentAssetId && !listed.has(currentAssetId) ? [...savedPages, currentAssetId] : savedPages;
}

/** The page preview's size in CSS pixels; `compact` is the short-viewport variant. */
export function previewPageSize(
  trimW: number,
  trimH: number,
  compact = false,
): { pageW: number; pageH: number } {
  const maxDim = compact ? 156 : 210;
  const ratio = trimW > 0 && trimH > 0 ? trimW / trimH : 148 / 210;
  let pageW = Math.max(compact ? 100 : 130, Math.min(maxDim, Math.round(maxDim * ratio)));
  let pageH = Math.round(pageW / ratio);
  if (pageH > maxDim + 10) {
    pageH = maxDim;
    pageW = Math.max(80, Math.round(pageH * ratio));
  }
  return { pageW, pageH };
}
