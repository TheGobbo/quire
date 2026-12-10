import type {
  AccentTargets,
  ChapterHeadingOrnamentPosition,
  ContractBounds,
  LayoutSpec,
  NodeSummary,
  TocConfig,
  TocPreviewEntry,
  TypographyPatch,
} from '@/client/types';

export type BookPreviewTab = 'chapter' | 'body' | 'pages';

export type BookPreviewLink =
  | 'chapterStart'
  | 'chapterHeading'
  | 'chapterTitle'
  | 'chapterLabel'
  | 'chapterHeadingOrnament'
  | 'chapterGap'
  | 'chapterAfter'
  | 'binding'
  | 'textFlow'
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
  | 'titlePage'
  | 'toc'
  | 'tocTitle'
  | 'tocStyle'
  | 'tocDepth'
  | 'endPage';

export const BOOK_PREVIEW_LINKS: readonly BookPreviewLink[] = [
  'chapterStart',
  'chapterHeading',
  'chapterTitle',
  'chapterLabel',
  'chapterHeadingOrnament',
  'chapterGap',
  'chapterAfter',
  'binding',
  'textFlow',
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
 * Non-numeric defaults for Reset Defaults (numeric defaults come from `ContractBounds`).
 * // mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::default, TocConfig::default,
 * // AccentTargets::default)
 */
export const BOOK_OPTIONS_ENUM_DEFAULTS = {
  chapter_start: 'recto',
  chapter_heading_style: 'centered',
  chapter_heading_font: null,
  monospace_font: null,
  chapter_title_case: 'as_written',
  accent_color: null,
  accent_targets: { headings: true, drop_cap: true, rules: true, running_head: false },
  chapter_label_mode: 'none',
  chapter_label_text: null,
  opening_lead_in: 'none',
  opening_lead_in_style: 'small_caps',
  chapter_heading_ornament_asset: null,
  chapter_heading_ornament_position: 'below',
  page_direction: 'ltr',
  text_direction: 'ltr',
  page_number_position: 'bottom_center',
  running_head_case: 'as_written',
  running_head_italic: true,
  running_head_recto: 'chapter',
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
    accent_targets: { ...BOOK_OPTIONS_ENUM_DEFAULTS.accent_targets },
    chapter_top_space_mm: bounds.chapter_top_space_mm.default,
    chapter_break_space_mm: bounds.chapter_break_space_mm.default,
    chapter_after_space_mm: bounds.chapter_after_space_mm.default,
    chapter_title_size_pt: bounds.chapter_title_size_pt.default,
    chapter_title_tracking_em: bounds.chapter_title_tracking_em.default,
    chapter_ornament_gap_mm: bounds.chapter_ornament_gap_mm.default,
    chapter_heading_ornament_height_mm: bounds.chapter_heading_ornament_height_mm.default,
    chapter_heading_ornament_opacity: bounds.chapter_heading_ornament_opacity.default,
    opening_lead_in_words: bounds.opening_lead_in_words.default,
    running_head_size_pt: bounds.running_head_size_pt.default,
    running_head_tracking_em: bounds.running_head_tracking_em.default,
    scene_break_height_mm: bounds.scene_break_height_mm.default,
    toc: {
      ...BOOK_OPTIONS_ENUM_DEFAULTS.toc,
      depth: bookHasGroups ? Math.min(2, bounds.toc_depth.max) : bounds.toc_depth.default,
    },
  };
}

/**
 * Opacity art starts at when it first moves behind the heading while still printing at full
 * strength, so a dark ornament does not bury the title. A UI starting point, not a core default.
 */
export const BEHIND_START_OPACITY = 0.3;

/** Patch for a new ornament position: moving behind at full strength also fades the art. */
export function ornamentPositionPatch(
  position: ChapterHeadingOrnamentPosition,
  currentOpacity: number,
  bounds: ContractBounds['layout'],
): TypographyPatch {
  const fullStrength = currentOpacity >= bounds.chapter_heading_ornament_opacity.max;
  if (position !== 'behind' || !fullStrength) {
    return { chapter_heading_ornament_position: position };
  }
  const { min, max } = bounds.chapter_heading_ornament_opacity;
  return {
    chapter_heading_ornament_position: position,
    chapter_heading_ornament_opacity: Math.min(max, Math.max(min, BEHIND_START_OPACITY)),
  };
}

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
  const rules: ReadonlyArray<[string, BookPreviewLink]> = [
    ['select-chapter-start', 'chapterStart'],
    ['select-heading-style', 'chapterHeading'],
    ['select-heading-font', 'chapterHeading'],
    ['chapter-title', 'chapterTitle'],
    ['chapter-label', 'chapterLabel'],
    ['chapter-ornament-gap', 'chapterGap'],
    ['heading-ornament', 'chapterHeadingOrnament'],
    ['input-chapter-after-space', 'chapterAfter'],
    ['select-page-direction', 'binding'],
    ['select-text-direction', 'textFlow'],
    ['select-page-number-position', 'pageNumbers'],
    ['input-chapter-top-space', 'chapterSink'],
    ['input-chapter-break-space', 'inlineGap'],
    ['accent-swatch', 'accentInk'],
    ['input-accent-custom', 'accentInk'],
    ['chip-accent-headings', 'accentHeadings'],
    ['chip-accent-drop-cap', 'accentDropCap'],
    ['chip-accent-rules', 'accentRules'],
    ['chip-accent-running-head', 'accentRunningHead'],
    ['drop-cap', 'dropCap'],
    ['lead-in', 'leadIn'],
    ['scene-break', 'sceneBreak'],
    ['switch-headers', 'runningHeaders'],
    ['running-head', 'runningHeaders'],
    ['switch-title-page', 'titlePage'],
    ['switch-toc-enabled', 'toc'],
    ['input-toc-title', 'tocTitle'],
    ['select-toc-style', 'tocStyle'],
    ['select-toc-depth', 'tocDepth'],
    ['switch-end-page', 'endPage'],
  ];
  return rules.find(([needle]) => selector.includes(needle))?.[1] ?? null;
}
