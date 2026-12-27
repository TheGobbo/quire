import type {
  AccentTargets,
  LayoutSpec,
  NodeId,
  NodeKind,
  NodeSummary,
  TocConfig,
  TocPreviewEntry,
} from '@/client/types';

export type BookPreviewTab = 'chapter' | 'body' | 'pages';

/**
 * The page margins, drawn as bands on the body spread with their measurements. Page & Paper owns
 * their fields, so Book Options draws the spread without them.
 */
export const MARGIN_LINKS = ['marginInner', 'marginOuter', 'marginTop', 'marginBottom'] as const;
export type MarginLink = (typeof MARGIN_LINKS)[number];

/**
 * The parts of the body spread Page & Paper's fields own, with the margins: the spine for the
 * binding direction and the text blocks for the text direction.
 */
export type SpreadDirectionLink = 'binding' | 'textFlow';

export type BookPreviewLink =
  | 'chapterStart'
  | 'chapterHeading'
  | 'chapterTitle'
  | 'chapterLabel'
  | 'chapterHeadingOrnament'
  | 'chapterGap'
  | 'chapterAfter'
  | 'pageNumbers'
  | 'chapterSink'
  | 'inlineGap'
  | 'accentInk'
  | 'accentHeadings'
  | 'accentDropCap'
  | 'accentRules'
  | 'accentRunningHead'
  | 'dropCap'
  | 'leadIn'
  | 'sceneBreak'
  | 'runningHeaders'
  | MarginLink
  | SpreadDirectionLink
  | 'titlePage'
  | 'toc'
  | 'tocTitle'
  | 'tocStyle'
  | 'tocDepth'
  | 'endPage';

/** The parts Book Options has fields for. */
export const BOOK_PREVIEW_LINKS: readonly BookPreviewLink[] = [
  'chapterStart',
  'chapterHeading',
  'chapterTitle',
  'chapterLabel',
  'chapterHeadingOrnament',
  'chapterGap',
  'chapterAfter',
  'pageNumbers',
  'chapterSink',
  'inlineGap',
  'accentInk',
  'accentHeadings',
  'accentDropCap',
  'accentRules',
  'accentRunningHead',
  'dropCap',
  'leadIn',
  'sceneBreak',
  'runningHeaders',
  'titlePage',
  'toc',
  'tocTitle',
  'tocStyle',
  'tocDepth',
  'endPage',
];

/** The accent target each `Apply to` chip link stands for. */
export const ACCENT_TARGET_LINKS = {
  accentHeadings: 'headings',
  accentDropCap: 'drop_cap',
  accentRules: 'rules',
  accentRunningHead: 'running_head',
} as const satisfies Partial<Record<BookPreviewLink, keyof AccentTargets>>;

export type AccentTargetLink = keyof typeof ACCENT_TARGET_LINKS;

/**
 * The untouched Contents heading, which core prints in the book's language.
 * // mirrors crates/quire-core/src/model/layout.rs (DEFAULT_TOC_TITLE)
 */
const DEFAULT_TOC_TITLE = 'Contents';

/** Combined form values bound by Book Options (`LayoutSpec` + `TocConfig`). */
export function hasInlineChapterGap(layout: Pick<LayoutSpec, 'chapter_start'>): boolean {
  return layout.chapter_start === 'same_page';
}

export type BookOptionsFormValues = LayoutSpec & { toc: TocConfig };

/**
 * Whether the chapter heading stacks more than one part (label, title, art above or below, rule),
 * so `chapter_ornament_gap_mm` has space to set.
 * // mirrors crates/quire-core/src/typeset/markup/mod.rs (build_heading_rules chapter stack)
 */
export function headingStackHasGap(layout: LayoutSpec): boolean {
  const art = Boolean(layout.chapter_heading_ornament_asset);
  const artInStack = art && layout.chapter_heading_ornament_position !== 'behind';
  const rule =
    layout.chapter_heading_style === 'ornamental' &&
    !(art && layout.chapter_heading_ornament_position === 'below');
  return layout.chapter_label_mode !== 'none' || artInStack || rule;
}

/**
 * A typed custom ink as sent to core: trimmed, with the `#` added when it was left out so `7a1f5c`
 * works. Core alone decides whether the result is a valid color.
 */
export function customInkInput(raw: string): string {
  const text = raw.trim();
  return text && !text.startsWith('#') ? `#${text}` : text;
}

/** Fine-press second inks offered as swatches; any other `#RRGGBB` is typed as custom. */
export const ACCENT_INK_PRESETS = [
  { id: 'venetianRed', hex: '#8B2626' },
  { id: 'rubricCrimson', hex: '#9E1B1B' },
  { id: 'deepOxblood', hex: '#6B1D1D' },
  { id: 'prussianBlue', hex: '#1E3A5F' },
  { id: 'forestGreen', hex: '#234B36' },
  { id: 'burnishedOchre', hex: '#8C5A1E' },
] as const;

export type AccentInkPresetId = (typeof ACCENT_INK_PRESETS)[number]['id'];

/** The preset a stored ink matches, ignoring case. */
export function accentPresetFor(color: string | null | undefined): AccentInkPresetId | null {
  const hex = color?.toUpperCase();
  return ACCENT_INK_PRESETS.find((p) => p.hex === hex)?.id ?? null;
}

/**
 * Returns the preview view that owns `link` when a control takes focus, changes, or is spotlit,
 * or `null` when the link is visible on the current view and should not switch views.
 */
export function viewForBookLink(link: BookPreviewLink, currentMode: BookPreviewTab): BookPreviewTab | null {
  switch (link) {
    // Ink and rules print on both spread views.
    case 'accentInk':
    case 'accentRules':
      return currentMode === 'pages' ? 'chapter' : null;
    case 'chapterStart':
    case 'chapterHeading':
    case 'chapterTitle':
    case 'chapterLabel':
    case 'chapterHeadingOrnament':
    case 'chapterGap':
    case 'chapterAfter':
    case 'chapterSink':
    case 'inlineGap':
    case 'accentHeadings':
    case 'accentDropCap':
    case 'dropCap':
    case 'leadIn':
      return currentMode === 'chapter' ? null : 'chapter';
    case 'pageNumbers':
    case 'runningHeaders':
    case 'accentRunningHead':
    case 'sceneBreak':
    case 'marginInner':
    case 'marginOuter':
    case 'marginTop':
    case 'marginBottom':
    case 'binding':
    case 'textFlow':
      return currentMode === 'body' ? null : 'body';
    case 'titlePage':
    case 'toc':
    case 'tocTitle':
    case 'tocStyle':
    case 'tocDepth':
    case 'endPage':
      return currentMode === 'pages' ? null : 'pages';
  }
}

/** True when any container (Part / Volume / Book) exists in the literary tree. */
export function hasBookContainers(nodes: readonly NodeSummary[]): boolean {
  for (const n of nodes) {
    if (n.kind === 'part' || n.kind === 'volume' || n.kind === 'book') return true;
    if (n.children.length > 0 && hasBookContainers(n.children)) return true;
  }
  return false;
}

/**
 * True while the Contents heading is the default, which core prints in the book's language.
 * // mirrors crates/quire-core/src/model/layout.rs (TocConfig::effective_title)
 */
export function usesDefaultTocTitle(title: string): boolean {
  const text = title.trim();
  return !text || text === DEFAULT_TOC_TITLE;
}

/** Highest outline level present in `toc_preview` (0 when empty). */
export function highestTocLevel(entries: readonly TocPreviewEntry[]): number {
  let max = 0;
  for (const e of entries) {
    if (e.level > max) max = e.level;
  }
  return max;
}

/** Counts custom book-page assignments: title, end, divider artworks, plus added pages. */
export function countCustomBookPages(
  layout: Pick<
    LayoutSpec,
    'title_page_asset' | 'end_page_asset' | 'divider_page_assets' | 'added_pages'
  >,
): number {
  const artworkCount = [
    layout.title_page_asset,
    layout.end_page_asset,
    ...Object.values(layout.divider_page_assets ?? {}),
  ].filter(Boolean).length;
  return artworkCount + (layout.added_pages?.length ?? 0);
}

/** One printable node in the active volume offered by the Specific chapter numbering picker. */
export interface VolumeChapterChoice {
  readonly id: NodeId;
  readonly kind: NodeKind;
  readonly label: string;
}

/**
 * Printable content nodes in the active volume, in reading order, matching core validation
 * (blocks > 0 or leaf without children; excludes blockless divider containers).
 */
export function collectVolumeChapters(
  tree: readonly NodeSummary[],
  activeVolumeNodeIds: readonly NodeId[] | undefined,
): VolumeChapterChoice[] {
  const allowed = activeVolumeNodeIds ? new Set(activeVolumeNodeIds) : null;
  const out: VolumeChapterChoice[] = [];
  const walk = (nodes: readonly NodeSummary[]) => {
    for (const node of nodes) {
      const printable = node.block_count > 0 || node.children.length === 0;
      if (printable && (!allowed || allowed.has(node.id))) {
        const label = (node.title.trim() || node.display_title?.trim() || `#${node.id}`).trim();
        out.push({ id: node.id, kind: node.kind, label });
      }
      if (node.children.length > 0) walk(node.children);
    }
  };
  walk(tree);
  return out;
}

/** Truncates a string to at most `maxChars` characters, appending an ellipsis when trimmed. */
export function cutText(text: string, maxChars: number): string {
  const clean = text.trim();
  if (clean.length <= maxChars) return clean;
  return `${clean.slice(0, Math.max(1, maxChars - 1)).trimEnd()}…`;
}
