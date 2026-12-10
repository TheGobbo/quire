import type {
  ContractBounds,
  NodeSummary,
  TocConfig,
  TocPreviewEntry,
  TypographyPatch,
} from '@/client/types';

export type BookPreviewTab = 'chapter' | 'body' | 'pages';

export type BookPreviewLink =
  | 'chapterStart'
  | 'chapterHeading'
  | 'chapterHeadingOrnament'
  | 'binding'
  | 'textFlow'
  | 'pageNumbers'
  | 'chapterSink'
  | 'inlineGap'
  | 'dropCap'
  | 'sceneBreak'
  | 'runningHeaders'
  | 'titlePage'
  | 'toc'
  | 'tocTitle'
  | 'tocStyle'
  | 'tocDepth'
  | 'endPage';

export const BOOK_PREVIEW_LINKS: readonly BookPreviewLink[] = [
  'chapterStart',
  'chapterHeading',
  'chapterHeadingOrnament',
  'binding',
  'textFlow',
  'pageNumbers',
  'chapterSink',
  'inlineGap',
  'dropCap',
  'sceneBreak',
  'runningHeaders',
  'titlePage',
  'toc',
  'tocTitle',
  'tocStyle',
  'tocDepth',
  'endPage',
];

/**
 * Non-numeric defaults for Reset Defaults (numeric defaults come from `ContractBounds`).
 * // mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::default, TocConfig::default)
 */
export const BOOK_OPTIONS_ENUM_DEFAULTS = {
  chapter_start: 'recto',
  chapter_heading_style: 'centered',
  chapter_heading_font: null,
  code_font_family: null,
  chapter_heading_ornament_asset: null,
  chapter_heading_ornament_position: 'below',
  page_direction: 'ltr',
  text_direction: 'ltr',
  page_number_position: 'bottom_center',
  scene_break_glyph: '* * *',
  scene_break_asset: null,
  drop_cap: { mode: 'none' },
  running_headers: true,
  include_title_page: true,
  include_end_page: false,
  toc: {
    enabled: false,
    title: 'Contents',
    style: 'classic',
    depth: 1,
  },
} as const satisfies TypographyPatch & { toc: TocConfig };

/** Builds the full Reset Defaults patch combining enum defaults with core `ContractBounds`. */
export function buildBookOptionsResetPatch(
  bounds: ContractBounds['layout'],
  bookHasGroups: boolean,
): TypographyPatch {
  return {
    ...BOOK_OPTIONS_ENUM_DEFAULTS,
    chapter_top_space_mm: bounds.chapter_top_space_mm.default,
    chapter_break_space_mm: bounds.chapter_break_space_mm.default,
    chapter_heading_ornament_height_mm: bounds.chapter_heading_ornament_height_mm.default,
    scene_break_height_mm: bounds.scene_break_height_mm.default,
    toc: {
      ...BOOK_OPTIONS_ENUM_DEFAULTS.toc,
      depth: bookHasGroups ? Math.min(2, bounds.toc_depth.max) : bounds.toc_depth.default,
    },
  };
}

/**
 * Returns the preview view that owns `link` when a control takes focus, changes, or is spotlit,
 * or `null` when the link is visible on the current view and should not switch views.
 */
export function viewForBookLink(
  link: BookPreviewLink,
  currentMode: BookPreviewTab,
  tocEnabled: boolean,
): BookPreviewTab | null {
  switch (link) {
    case 'binding':
      return null;
    case 'textFlow':
      return currentMode === 'pages' && !tocEnabled ? 'chapter' : null;
    case 'chapterStart':
    case 'chapterHeading':
    case 'chapterHeadingOrnament':
    case 'chapterSink':
    case 'inlineGap':
    case 'dropCap':
      return 'chapter';
    case 'pageNumbers':
    case 'runningHeaders':
    case 'sceneBreak':
      return 'body';
    case 'titlePage':
    case 'toc':
    case 'tocTitle':
    case 'tocStyle':
    case 'tocDepth':
    case 'endPage':
      return 'pages';
  }
}

/**
 * Un-clamped sink scale rule: page scale while `v <= knee`, then 2/3 scale on the tail so the
 * last step of the core range still moves the heading block visibly.
 */
export function squeezeSink(v: number, max: number, room: number): number {
  const val = Math.max(0, v);
  if (max <= 0 || room <= 0) return 0;
  if (max <= room) return val;
  const knee = room - 2 * (max - room);
  if (knee <= 0) return (val * room) / max;
  return val <= knee ? val : knee + ((val - knee) * 2) / 3;
}

/**
 * Exaggerated small-distance curve (`offsetShift(gap, room, 3)`) so 0.5mm drop-cap gap steps
 * visibly separate the cap box from the opening paragraph rules without ever overflowing `room`.
 */
export function exaggeratedDropCapGap(gapMm: number, roomMm: number): number {
  const g = Math.max(0, gapMm);
  if (g === 0 || roomMm <= 0) return 0;
  const linear = g * 3;
  return (roomMm * linear) / (roomMm + linear);
}

/** True when any container (Part / Volume / Book) exists in the literary tree. */
export function hasBookContainers(nodes: readonly NodeSummary[]): boolean {
  for (const n of nodes) {
    if (n.kind === 'part' || n.kind === 'volume' || n.kind === 'book') return true;
    if (n.children.length > 0 && hasBookContainers(n.children)) return true;
  }
  return false;
}

/** Highest outline level present in `toc_preview` (0 when empty). */
export function highestTocLevel(entries: readonly TocPreviewEntry[]): number {
  let max = 0;
  for (const e of entries) {
    if (e.level > max) max = e.level;
  }
  return max;
}

/** Truncates a string to at most `maxChars` characters, appending an ellipsis when trimmed. */
export function cutText(text: string, maxChars: number): string {
  const clean = text.trim();
  if (clean.length <= maxChars) return clean;
  return `${clean.slice(0, Math.max(1, maxChars - 1)).trimEnd()}…`;
}

/** Wraps a title into at most `maxLines` lines of at most `maxChars` characters each. */
export function wrapTitleLines(text: string, maxChars = 14, maxLines = 3): string[] {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  const lines: string[] = [];
  let cur = '';
  for (let i = 0; i < words.length; i += 1) {
    const word = words[i];
    const next = cur ? `${cur} ${word}` : word;
    if (next.length <= maxChars) {
      cur = next;
    } else {
      if (lines.length === maxLines - 1) {
        const rest = cur ? `${cur} ${words.slice(i).join(' ')}` : words.slice(i).join(' ');
        lines.push(cutText(rest, maxChars));
        return lines;
      }
      if (cur) {
        lines.push(cur);
        cur = word.length > maxChars ? cutText(word, maxChars) : word;
      } else {
        lines.push(cutText(word, maxChars));
        cur = '';
      }
    }
  }
  if (cur) lines.push(cur);
  return lines.slice(0, maxLines);
}

/** Maps a Command Palette spotlight selector inside Book Options to its preview link key. */
export function linkForBookOptionsSelector(selector: string): BookPreviewLink | null {
  if (selector.includes('select-chapter-start')) return 'chapterStart';
  if (selector.includes('select-heading-style') || selector.includes('select-heading-font')) {
    return 'chapterHeading';
  }
  if (selector.includes('heading-ornament')) return 'chapterHeadingOrnament';
  if (selector.includes('select-page-direction')) return 'binding';
  if (selector.includes('select-text-direction')) return 'textFlow';
  if (selector.includes('select-page-number-position')) return 'pageNumbers';
  if (selector.includes('input-chapter-top-space')) return 'chapterSink';
  if (selector.includes('input-chapter-break-space')) return 'inlineGap';
  if (selector.includes('select-drop-cap')) return 'dropCap';
  if (selector.includes('input-drop-cap-lines') || selector.includes('input-drop-cap-gap')) return 'dropCap';
  if (selector.includes('scene-break')) return 'sceneBreak';
  if (selector.includes('switch-headers')) return 'runningHeaders';
  if (selector.includes('switch-title-page')) return 'titlePage';
  if (selector.includes('switch-toc-enabled')) return 'toc';
  if (selector.includes('input-toc-title')) return 'tocTitle';
  if (selector.includes('select-toc-style')) return 'tocStyle';
  if (selector.includes('select-toc-depth')) return 'tocDepth';
  if (selector.includes('switch-end-page')) return 'endPage';
  return null;
}
