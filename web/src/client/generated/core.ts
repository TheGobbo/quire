// This file is auto-generated from Rust types in `crates/quire-core` via `ts-rs`.
// Do not edit manually; run `make ts-bindings` to regenerate.

export type NodeId = number;

export type AssetId = string;

export type SourceKind = "epub" | "pdf";

export type SourceFormat = "epub" | "docx" | "markdown" | "plain_text" | "html" | "combined";

export type CombineMode = "auto" | "wrap_as_parts" | "wrap_as_books" | "wrap_as_volumes" | "flat";

export type StructurePolicy = "auto" | "h1_parts_h2_chapters" | "h1_chapters" | "h2_chapters" | "single_chapter";

export type PreambleDecision = "none" | "front_matter" | "chapter";

export type TocResolution = { 
/**
 * Entries kept as headings inside the chapter they fall in.
 */
in_text_entries: number, 
/**
 * Entries that point where an earlier entry points.
 */
alias_entries: number, 
/**
 * Entries whose file or fragment is missing.
 */
dangling_entries: number, 
/**
 * Contents, landmarks, and page-list `<nav>`s left out of the navigation document.
 */
nav_lists_skipped: number, 
/**
 * Reading-order items marked `linear="no"`, imported in place.
 */
non_linear_items: number, 
/**
 * Entries a contents-list limit changed: group labels left out past
 * `MAX_TOC_GROUP_LABELS`, and entries kept as plain nodes past `MAX_TOC_CONTAINERS` or
 * `MAX_CONTAINER_DEPTH`.
 */
entries_over_limit: number, 
/**
 * The contents list gave one body chapter that kept its own entries as in-text headings,
 * so that chapter was read as a wrapper and its entries became the chapters.
 */
lone_chapter_unwrapped: boolean, 
/**
 * Untitled reading-order files with no contents entry, joined to the chapter before them.
 * A book whose contents list names one chapter but whose spine holds many files shows
 * here as one long chapter worth splitting.
 */
joined_spine_files: number, };

export type StructureDecision = { policy: StructurePolicy, split_rule: ImportSplitRule, part_level?: number | null, chapter_level?: number | null, heading_counts: [number, number, number, number, number, number], part_count: number, chapter_count: number, untitled_chapters: number, untitled_parts: number, dropped_empty_subheadings: number, dropped_empty_sections: number, preamble: PreambleDecision, 
/**
 * How an EPUB table of contents resolved, when anything needs telling.
 */
toc?: TocResolution | null, };

export type CombineOptions = { title?: string | null, authors?: Array<string> | null, mode: CombineMode, structure_policy: StructurePolicy, };

export type AppendOptions = { mode: CombineMode, structure_policy: StructurePolicy, 
/**
 * Existing 1-based physical volume ID to receive appended chapters.
 * Defaults to the last physical volume when omitted and `new_volume_title` is `None`.
 */
target_volume_id?: number | null, 
/**
 * Optional title for a newly created physical volume receiving appended chapters.
 * Mutually exclusive with `target_volume_id`.
 */
new_volume_title?: string | null, };

export type ProjectCapabilities = { can_edit_structure: boolean, can_edit_text: boolean, can_typeset: boolean, can_impose: boolean, can_configure_images: boolean, can_split_volumes: boolean, can_preview_chapter: boolean, can_nudge_trailing_pages: boolean, };

export type PdfSourceInfo = { page_count: number, page_width_mm: number, page_height_mm: number, max_page_width_mm?: number, max_page_height_mm?: number, mixed_page_sizes: boolean, };

export type NodeKind = "front_matter" | "part" | "volume" | "book" | "chapter" | "back_matter";

export type NumericBound = { min: number, max: number, default: number, };

export type IntBound = { min: number, max: number, default: number, };

export type LayoutBounds = { trim_width_mm: NumericBound, trim_height_mm: NumericBound, margin_inner_mm: NumericBound, margin_outer_mm: NumericBound, margin_top_mm: NumericBound, margin_bottom_mm: NumericBound, font_size_pt: NumericBound, leading_pt: NumericBound, leading_ratio: NumericBound, indent_em: NumericBound, chapter_top_space_mm: NumericBound, chapter_break_space_mm: NumericBound, chapter_heading_ornament_height_mm: NumericBound, chapter_heading_ornament_opacity: NumericBound, chapter_title_size_pt: NumericBound, chapter_title_tracking_em: NumericBound, chapter_label_max_chars: number, chapter_ornament_gap_mm: NumericBound, chapter_after_space_mm: NumericBound, opening_lead_in_words: IntBound, running_head_size_pt: NumericBound, running_head_tracking_em: NumericBound, page_number_size_pt: NumericBound, page_number_first: IntBound, scene_break_height_mm: NumericBound, drop_cap_lines: IntBound, drop_cap_gap_mm: NumericBound, toc_depth: IntBound, };

export type NudgeBounds = { max_leading_delta_pt: NumericBound, max_tracking_em: NumericBound, };

export type ChapterOverrideBounds = { leading_delta_pt: NumericBound, tracking_em: NumericBound, };

export type ImageBounds = { width_percent: NumericBound, zoom: NumericBound, offset_x: NumericBound, offset_y: NumericBound, contrast: NumericBound, brightness: NumericBound, max_caption_chars: number, max_asset_bytes: number, max_batch_files: number, max_batch_input_bytes: number, max_batch_zip_entries: number, };

export type PageArtworkBounds = { zoom: NumericBound, cover_zoom_min: number, offset_x: NumericBound, offset_y: NumericBound, };

export type PageOrnamentBounds = { height_mm: NumericBound, opacity: NumericBound, gap_mm: NumericBound, };

export type PageDesignBounds = { max_added_pages: number, max_title_chars: number, max_subtitle_chars: number, max_added_page_name_chars: number, max_added_page_text_chars: number, max_added_page_source_chars: number, };

export type EditBounds = { max_find_replace_chars: number, max_word_filter_chars: number, max_block_bytes: number, max_undo_depth: number, };

export type ImportBounds = { max_combine_files: number, max_combine_input_bytes: number, max_preset_json_bytes: number, max_source_pdf_bytes: number, max_archive_total_bytes: number, max_archive_container_bytes: number, };

export type ChapterBreakMatch = "headings" | "chapter_label" | "numeral" | "starts_with" | "centered" | "bold" | "scene_breaks" | "regex";

export type ChapterSplitBounds = { 
/**
 * Longest block text, in characters, that text and format rules read.
 */
max_chars: IntBound, 
/**
 * Longest title a split may take from a block.
 */
max_title_chars: number, 
/**
 * Longest prefix or pattern a rule accepts, in characters.
 */
max_pattern_chars: number, 
/**
 * Most candidates a report lists, and most points one split takes.
 */
max_candidates: number, 
/**
 * What `max_chars` and `include_headings` apply to: a rule, or a format rule's signal.
 */
text_matches: Array<ChapterBreakMatch>, };

export type ImpositionBounds = { sheet_width_mm: NumericBound, sheet_height_mm: NumericBound, sheets_per_signature: IntBound, creep_mm: NumericBound, back_offset_x_mm: NumericBound, back_offset_y_mm: NumericBound, print_offset_x_mm: NumericBound, print_offset_y_mm: NumericBound, sheet_margin_mm: NumericBound, front_flyleaves: IntBound, back_flyleaves: IntBound, paper_caliper_mm: NumericBound, 
/**
 * Range `preview_imposition` accepts. Only `paper_caliper_mm` can be saved.
 */
preview_caliper_mm: NumericBound, default_sewing_mode: SewingMarksMode, default_sewing_style: SewingMarkStyle, sewing_stations: IntBound, sewing_margin_mm: NumericBound, sewing_tape_width_mm: NumericBound, };

export type CompileLimits = { max_words: number, max_pages: number, };

export type CompileBounds = { low_memory: CompileLimits, balanced: CompileLimits, fast: CompileLimits, words_per_override_page: number, };

export type ContractBounds = { layout: LayoutBounds, nudge: NudgeBounds, chapter_override: ChapterOverrideBounds, image: ImageBounds, page_artwork: PageArtworkBounds, page_ornament: PageOrnamentBounds, page_design: PageDesignBounds, edit: EditBounds, import: ImportBounds, chapter_split: ChapterSplitBounds, split_target_pages: IntBound, 
/**
 * Pages one chapter preview renders.
 */
preview_pages: IntBound, imposition: ImpositionBounds, compile: CompileBounds, };

export type TitlePageLines = { title: string, subtitle?: string | null, author?: string | null, };

export type EndPageLines = { title: string, subtitle?: string | null, 
/**
 * Core default closing heading when `end_page_title` is empty (localized by book language).
 */
default_title: string, 
/**
 * Core default secondary line when `end_page_title` and `end_page_subtitle` are empty.
 */
default_subtitle?: string | null, };

export type ChapterLabelWord = { before: string, after: string, };

export type BookLanguage = { 
/**
 * Tag used when `LayoutSpec.language` is not set.
 */
automatic: string, 
/**
 * Whether `automatic` comes from the manuscript. `false` when the manuscript names no
 * language Quire can use, so the volume is set as English until one is chosen.
 */
detected: boolean, 
/**
 * Language code the volume is typeset in.
 */
typeset: string, 
/**
 * Whether hyphenation patterns exist for `typeset`.
 */
hyphenates: boolean, 
/**
 * Tags offered for `LayoutSpec.language`. Any other valid BCP-47 tag is accepted too.
 */
choices: Array<string>, };

export type PageDirection = "ltr" | "rtl";

export type TextDirection = "ltr" | "rtl";

export type SourceWritingMode = "horizontal_ltr" | "horizontal_rtl" | "vertical_rl";

export type ChapterStart = "recto" | "next_page" | "same_page";

export type ChapterHeadingStyle = "centered" | "left" | "ornamental";

export type ChapterHeadingOrnamentPosition = "above" | "below" | "behind";

export type PageNumberPosition = "none" | "bottom_center" | "bottom_outer" | "top_outer";

export type PageNumberStart = { "mode": "first_page" } | { "mode": "first_chapter" } | { "mode": "chapter", node_id: NodeId, };

export type TextCase = "as_written" | "uppercase" | "small_caps";

export type AccentTargets = { 
/**
 * Chapter titles and label lines, divider titles, and the Contents title.
 */
headings: boolean, 
/**
 * Typographic drop caps. Woodcut images keep their own ink.
 */
drop_cap: boolean, 
/**
 * Hairlines under chapter headings and the words of title, divider and end pages, and the text
 * scene-break glyph. Image ornaments keep their own ink.
 */
rules: boolean, 
/**
 * Running-head text (page numbers stay black).
 */
running_head: boolean, };

export type AccentTargetsPatch = { headings?: boolean, drop_cap?: boolean, rules?: boolean, running_head?: boolean, };

export type ChapterLabelMode = "none" | "number" | "roman" | "labeled_number" | "labeled_roman";

export type OpeningLeadIn = "none" | "first_line" | "words";

export type OpeningLeadInStyle = "small_caps" | "uppercase" | "bold_uppercase";

export type RunningHeadRecto = "chapter" | "part_and_chapter" | "book";

export type TocStyle = "classic" | "clean" | "compact";

export type TocConfig = { enabled: boolean, title: string, style: TocStyle, depth: number, };

export type DropCapStyle = { "mode": "none" } | { "mode": "typographic", font_family?: string | null, lines: number, gap_mm: number, } | { "mode": "woodcut_images", assets_by_letter: Record<string, AssetId>, lines: number, gap_mm: number, };

export type ChapterOverride = { leading_delta_pt: number, tracking_em: number, drop_cap_asset?: AssetId | null, drop_cap_letter?: string | null, };

export type ImagePlacement = "inline" | "full_page_plate" | "hidden";

export type ImageRotation = "deg0" | "deg90" | "deg180" | "deg270";

export type ImageAlignment = "left" | "center" | "right";

export type PageArtworkFit = "contain" | "cover" | "margins";

export type PageArtworkFraming = { fit: PageArtworkFit, rotation: ImageRotation, 
/**
 * Scale multiplier (`0.25..=3.0`, default `1.0`). Under `cover` fit, values below `1.0`
 * clamp to `1.0` so the artwork always fills the page with no empty gaps.
 */
zoom: number, 
/**
 * Horizontal focal position in `[-1.0, 1.0]` (`-1.0` = left, `0.0` = center, `1.0` = right).
 */
offset_x: number, 
/**
 * Vertical focal position in `[-1.0, 1.0]` (`-1.0` = top, `0.0` = center, `1.0` = bottom).
 */
offset_y: number, };

export type PageArtworkFramingPatch = { fit?: PageArtworkFit, rotation?: ImageRotation, 
/**
 * Scale multiplier (`0.25..=3.0`; default `1.0`).
 */
zoom?: number, 
/**
 * Horizontal focal position (`-1.0..=1.0`; `0.0` = center).
 */
offset_x?: number, 
/**
 * Vertical focal position (`-1.0..=1.0`; `0.0` = center).
 */
offset_y?: number, };

export type PageOrnamentSpec = { asset?: AssetId | null, 
/**
 * Placement of `asset` relative to the page's words.
 */
position: ChapterHeadingOrnamentPosition, 
/**
 * Height in mm (default `14.0`). A page with less room prints it lower.
 */
height_mm: number, 
/**
 * Opacity of the ornament when it prints `behind` the words (default `1.0`).
 */
opacity: number, 
/**
 * Space in mm between the stacked words, ornament and rule. Like `show_rule`, it starts at a
 * value of its own on each page, so a stored ornament always names it.
 */
gap_mm: number, 
/**
 * Print a hairline rule below the words.
 */
show_rule: boolean, };

export type PageOrnamentPatch = { 
/**
 * Ornament image (`null` clears).
 */
asset?: AssetId | null, position?: ChapterHeadingOrnamentPosition, height_mm?: number, opacity?: number, gap_mm?: number, show_rule?: boolean, };

export type ImageSpec = { placement: ImagePlacement, 
/**
 * Convert to 8-bit grayscale for crisp B&W laser printing.
 */
grayscale: boolean, 
/**
 * Linear contrast multiplier (`1.0` = unchanged, `> 1.0` = punchier black/white).
 */
contrast: number, 
/**
 * Brightness offset in `[-1.0, 1.0]` (`0.0` = unchanged).
 */
brightness: number, 
/**
 * Width percentage of body column for `Inline` placement (default `85.0`).
 */
width_percent: number, 
/**
 * When true (default), inline raster images never print below 150 DPI: the printed width is
 * the lower of `width_percent` and the image's 150 DPI natural width. Independent of
 * `width_percent`; it stays on until it is set to false.
 */
cap_to_natural_size: boolean, 
/**
 * `None` prints the source caption, a blank string hides it, any other text replaces it.
 */
caption_override: string | null, 
/**
 * Per-occurrence caption overrides keyed by `"{node_id}:{block_idx}"` (or
 * `"{node_id}:{block_idx}.{child_idx}"` inside nested blockquotes). Checked before
 * `caption_override` so editing one figure does not clobber another use of the same asset.
 */
occurrence_caption_overrides?: { [key in string]: string }, 
/**
 * Quarter-turn clockwise rotation (`deg0`, `deg90`, `deg180`, `deg270`).
 */
rotation: ImageRotation, 
/**
 * Horizontal alignment in the text column for `Inline` placement (default `center`).
 */
alignment: ImageAlignment, 
/**
 * Page fit mode for `FullPagePlate` placement (default `margins`).
 */
plate_fit: PageArtworkFit, 
/**
 * Crop zoom multiplier inside the image frame (`1.0..=3.0`, default `1.0`).
 */
zoom: number, 
/**
 * Horizontal focal position in `[-1.0, 1.0]` (`-1.0` = left, `0.0` = center, `1.0` = right).
 */
offset_x: number, 
/**
 * Vertical focal position in `[-1.0, 1.0]` (`-1.0` = top, `0.0` = center, `1.0` = bottom).
 */
offset_y: number, };

export type ImageSpecPatch = { placement?: ImagePlacement, grayscale?: boolean, 
/**
 * Linear contrast multiplier (`1.0` = unchanged, `>1.0` = punchier B&W; `0.1..=5.0`).
 */
contrast?: number, 
/**
 * Brightness offset (`-1.0..=1.0`).
 */
brightness?: number, 
/**
 * Inline width percentage of text column (`5..=100`; default `85`). Does not change
 * `cap_to_natural_size`, so a capped image prints at the lower of the two widths.
 */
width_percent?: number, 
/**
 * Cap inline raster images at their 150 DPI natural width (default `true`). Stays on until
 * set to `false`; setting `width_percent` alone leaves it unchanged.
 */
cap_to_natural_size?: boolean, 
/**
 * Printed caption: `null` restores the source caption, `""` hides it, other text replaces it.
 */
caption_override?: string | null, 
/**
 * Per-occurrence caption overrides keyed by `"{node_id}:{block_idx}"`.
 * Omitted leaves existing entries unchanged; `null` clears all occurrence overrides; a map
 * merges entries (`null` value removes that occurrence's override, `""` hides it, other text
 * replaces it).
 */
occurrence_caption_overrides?: Record<string, string | null> | null, 
/**
 * Quarter-turn clockwise rotation (`deg0`, `deg90`, `deg180`, `deg270`).
 */
rotation?: ImageRotation, 
/**
 * Horizontal alignment in the text column for `Inline` placement (`left`, `center`, `right`).
 */
alignment?: ImageAlignment, 
/**
 * Page fit mode for `FullPagePlate` placement (`margins`, `contain`, `cover`).
 */
plate_fit?: PageArtworkFit, 
/**
 * Crop zoom multiplier inside the image frame (`1.0..=3.0`; default `1.0`).
 */
zoom?: number, 
/**
 * Horizontal focal position (`-1.0..=1.0`; `0.0` = center).
 */
offset_x?: number, 
/**
 * Vertical focal position (`-1.0..=1.0`; `0.0` = center).
 */
offset_y?: number, };

export type AddedPageKind = "half_title" | "dedication" | "epigraph" | "credits" | "blank_leaf";

export type AddedPageStart = "recto" | "next_page";

export type AddedPagePosition = { "slot": "before_title" } | { "slot": "after_title" } | { "slot": "before_contents" } | { "slot": "after_contents" } | { "slot": "after_divider", node_id: NodeId, } | { "slot": "before_end" };

export type AddedPage = { 
/**
 * Stable identifier within the volume (`1..=64` ASCII `[A-Za-z0-9_-]`; empty string auto-assigns on patch).
 */
id: string, kind: AddedPageKind, position: AddedPagePosition, starts_on: AddedPageStart, name: string, heading?: string | null, text?: string | null, source?: string | null, asset_id?: AssetId | null, framing: PageArtworkFraming, list_in_contents: boolean, enabled: boolean, };

export type LayoutSpec = { trim_width_mm: number, trim_height_mm: number, margin_inner_mm: number, margin_outer_mm: number, margin_top_mm: number, margin_bottom_mm: number, 
/**
 * Whether the trim follows the room one page has on the sheet. Stored layouts without it
 * keep their typed trim.
 */
page_size: PageSizeMode, 
/**
 * The margins set by hand and the page they were set on. A Fit page scales its margins from
 * them, so a round trip through other folds returns them exactly.
 */
margin_anchor?: MarginAnchor | null, font_family: string, font_size_pt: number, leading_pt: number, indent_em: number, 
/**
 * Book language the binder set, as a BCP-47 tag: hyphenation, quotes, chapter labels and the
 * titles Quire writes follow it. `None` uses the manuscript's own language.
 */
language?: string | null, text_direction: TextDirection, page_direction: PageDirection, chapter_start: ChapterStart, chapter_break_space_mm: number, chapter_top_space_mm: number, chapter_heading_style: ChapterHeadingStyle, 
/**
 * Optional display font family for chapter headings, dividers, and Contents title;
 * `None` uses `font_family`.
 */
chapter_heading_font?: string | null, 
/**
 * Optional monospace font family for preformatted text (code listings, ASCII art, tables
 * set in spaces); `None` sets it in `font_family`.
 */
monospace_font?: string | null, 
/**
 * Chapter title size in pt.
 */
chapter_title_size_pt: number, chapter_title_case: TextCase, 
/**
 * Chapter title letterspacing in em (zeroed for right-to-left and cursive-joining scripts).
 */
chapter_title_tracking_em: number, 
/**
 * Second ink as `#RRGGBB` for the elements `accent_targets` selects; `None` prints all text in
 * black.
 */
accent_color?: string | null, accent_targets: AccentTargets, chapter_label_mode: ChapterLabelMode, 
/**
 * Word printed before the number in labeled modes; `None` uses the book language's word for
 * "Chapter".
 */
chapter_label_text?: string | null, opening_lead_in: OpeningLeadIn, 
/**
 * Words set in capitals when `opening_lead_in` is `words`.
 */
opening_lead_in_words: number, opening_lead_in_style: OpeningLeadInStyle, 
/**
 * Space in mm between the stacked label, title, ornament, and rule of a chapter heading.
 */
chapter_ornament_gap_mm: number, 
/**
 * Space in mm between the chapter heading and the opening text.
 */
chapter_after_space_mm: number, 
/**
 * Optional custom ornament image asset printed above, below, or behind chapter headings.
 */
chapter_heading_ornament_asset?: AssetId | null, 
/**
 * Placement of `chapter_heading_ornament_asset` relative to chapter titles.
 */
chapter_heading_ornament_position: ChapterHeadingOrnamentPosition, 
/**
 * Target height in mm for custom chapter-heading ornament images (default `8.0`).
 */
chapter_heading_ornament_height_mm: number, 
/**
 * Opacity of the ornament when it prints `behind` the heading (default `1.0`).
 */
chapter_heading_ornament_opacity: number, include_title_page: boolean, justify: boolean, hyphenate: boolean, widow_orphan_control: boolean, running_headers: boolean, 
/**
 * Where the page number sits on each body page. Books saved before the rename stored it
 * as `folio_position`.
 */
page_number_position: PageNumberPosition, page_number_size_pt: number, page_number_start: PageNumberStart, page_number_first: number, running_head_size_pt: number, running_head_case: TextCase, running_head_italic: boolean, 
/**
 * Running-head letterspacing in em (zeroed for right-to-left and cursive-joining scripts).
 */
running_head_tracking_em: number, running_head_recto: RunningHeadRecto, scene_break_glyph: string, 
/**
 * Optional custom fleuron / ornament image asset for scene breaks.
 */
scene_break_asset?: AssetId | null, 
/**
 * Target height in mm for custom scene-break ornament images (default `10.0`, range `4.0..=35.0`).
 */
scene_break_height_mm: number, 
/**
 * Optional external full-page artwork replacing the auto-generated typographic Title page.
 */
title_page_asset?: AssetId | null, 
/**
 * Framing (fit, rotation, zoom, focal offset) for `title_page_asset`.
 */
title_page_framing: PageArtworkFraming, 
/**
 * Ornament and rule of the typographic Title page.
 */
title_page_ornament: PageOrnamentSpec, 
/**
 * Optional external full-page artwork replacing specific Book/Part/Volume half-title divider pages.
 */
divider_page_assets?: Record<string, AssetId>, 
/**
 * Framing overrides for specific divider page artworks.
 */
divider_page_framings?: Record<string, PageArtworkFraming>, 
/**
 * Ornament and rule of every divider page that has no full-page artwork of its own.
 */
divider_ornament: PageOrnamentSpec, 
/**
 * Append a closing / End-of-Volume page after the final chapter (default `false`).
 */
include_end_page: boolean, 
/**
 * Optional heading for the End-of-Volume page (defaults to `End of <subtitle>` or `End of <title>`).
 */
end_page_title?: string | null, 
/**
 * Optional secondary line / colophon note for the End-of-Volume page.
 */
end_page_subtitle?: string | null, 
/**
 * Optional external full-page artwork replacing the typographic End-of-Volume page.
 */
end_page_asset?: AssetId | null, 
/**
 * Framing (fit, rotation, zoom, focal offset) for `end_page_asset`.
 */
end_page_framing: PageArtworkFraming, 
/**
 * Ornament and rule of the typographic End-of-Volume page.
 */
end_page_ornament: PageOrnamentSpec, 
/**
 * User-added single-page binder inserts (half-title, credits/verso, dedication, epigraph, blank leaf).
 */
added_pages?: Array<AddedPage>, drop_cap: DropCapStyle, chapter_overrides: Record<string, ChapterOverride>, 
/**
 * Per-block indices wrapped in Typst `block(sticky: true)` to keep a paragraph, heading,
 * or scene break attached to the following block (manual widow/orphan fine-tuning).
 */
keep_with_next_blocks?: Record<string, Array<number>>, };

export type PageSizeMode = "fixed" | "fit_sheet";

export type MarginAnchor = { inner_mm: number, outer_mm: number, top_mm: number, bottom_mm: number, page_width_mm: number, page_height_mm: number, };

export type TrimPreset = "a5" | "trade" | "pocket" | "royal";

export const SHEET_PRESETS = [["A4",297.0,210.0,false],["Letter",279.4,215.9,true],["Legal",355.6,215.9,true],["A3",420.0,297.0,false],["Tabloid",431.8,279.4,true]] as const;

export type ImpositionFormat = "folio" | "quarto" | "octavo" | "sextodecimo";

export type FlipEdge = "short_edge" | "long_edge";

export type DuplexMode = "duplex" | "manual_duplex" | "fronts_only" | "backs_only";

export type ScalingMode = "original" | "fit";

export type CreepMode = "manual" | "auto";

export type PagePositioning = "spine_aligned" | "centered";

export type MarkTone = "black" | "dark_gray" | "light_gray";

export type MarkLineStyle = "solid" | "dashed" | "dotted";

export type SewingMarkStyle = "ring" | "crosshair" | "tick" | "micro_dot";

export type SewingMarksMode = "none" | "spine_outside" | "signature_center" | "all_folios";

export type SewingMarksSpec = { mode: SewingMarksMode, 
/**
 * Total sewing stations along the spine (2..=12; outer 2 are kettle-stitch stations).
 */
stations: number, 
/**
 * Distance (mm) from head and tail of the trimmed page to the outer kettle-stitch marks.
 */
margin_mm: number, 
/**
 * Width of linen sewing tapes (mm). `0.0` prints single holes; `> 0` prints paired holes straddling each inner tape.
 */
tape_width_mm: number, 
/**
 * Visual glyph style for sewing station marks (`ring`, `crosshair`, `tick`, or `micro_dot`).
 */
style: SewingMarkStyle, };

export type BlankPlacement = "all_at_back" | "split" | "more_in_front" | "more_in_back" | "all_at_front";

export type SourceRotation = "none" | "cw90" | "ccw90" | "odd_cw_even_ccw" | "odd_ccw_even_cw";

export type ImpositionSpec = { sheet_width_mm: number, sheet_height_mm: number, 
/**
 * Folding format: Folio (2-up, 4 pp/sheet), Quarto (4-up, 8 pp/sheet), Octavo (8-up, 16 pp/sheet), or Sextodecimo (16-up, 32 pp/sheet).
 */
format: ImpositionFormat, sheets_per_signature: number, balance_signatures: boolean, 
/**
 * Use the same sheet count for every signature. Added pages follow `blank_placement`.
 */
uniform_signatures: boolean, 
/**
 * Optional explicit sheets-per-signature schedule (e.g. `[4, 4, 4, 3]`), overriding `sheets_per_signature` + `balance_signatures`.
 */
custom_signatures?: Array<number> | null, flip_edge: FlipEdge, 
/**
 * Duplex vs manual single-sided printing order.
 */
duplex_mode: DuplexMode, 
/**
 * For `manual_duplex` and `backs_only`, reverse back-side order so re-fed paper stacks match front-to-back.
 */
reverse_manual_backs: boolean, 
/**
 * Total inward creep compensation (mm) from outermost bifolium (0) to innermost bifolium (`creep_mm`).
 * Applied when `creep_mode` is `manual`.
 */
creep_mm: number, 
/**
 * `manual` applies `creep_mm`; `auto` derives the total from the paper caliper and the plan.
 */
creep_mode: CreepMode, 
/**
 * Back-side registration offsets (mm), relative to the front. The back
 * also moves by the print correction: see `side_offset_mm`.
 */
back_offset_x_mm: number, back_offset_y_mm: number, 
/**
 * Whole-print correction (mm) in the front's upright frame. Both sides move together.
 */
print_offset_x_mm: number, print_offset_y_mm: number, 
/**
 * Whether the printer position was checked with the calibration sheet. Only an explicit
 * patch sets it; offsets alone never do.
 */
printer_checked: boolean, 
/**
 * Page inset from the sheet edge (mm), applied before the print correction moves
 * either side. Marks can print in it.
 */
sheet_margin_mm: number, 
/**
 * True 1:1 (`original`) vs proportional cell fit (`fit`).
 */
scaling_mode: ScalingMode, 
/**
 * Hug spine/head folds (`spine_aligned`) vs center inside each cell (`centered`).
 */
page_positioning: PagePositioning, fold_marks: boolean, trim_marks: boolean, collation_marks: boolean, 
/**
 * Print subtle head/tail spine boundary ticks along the outer spine fold.
 */
spine_bounds_marks: boolean, 
/**
 * Ink tone/strength for bindery marks (`black`, `dark_gray`, or `light_gray`).
 */
mark_tone: MarkTone, 
/**
 * Stroke style for fold, trim, and spine-bound guide lines (`solid`, `dashed`, or `dotted`).
 */
mark_line_style: MarkLineStyle, 
/**
 * Needle-station and kettle-stitch sewing guides along the signature fold.
 */
sewing_marks: SewingMarksSpec, 
/**
 * Physical page progression direction (`ltr` = left-bound, `rtl` = right-bound).
 */
page_direction: PageDirection, 
/**
 * Where printer padding blank pages are placed relative to the book's text.
 */
blank_placement: BlankPlacement, 
/**
 * Extra blank flyleaves (1 leaf = 2 pages) placed at the very front of the first signature.
 */
front_flyleaves: number, 
/**
 * Extra blank flyleaves (1 leaf = 2 pages) placed at the very back of the last signature.
 */
back_flyleaves: number, 
/**
 * Rebuild signatures from a 1-based page selection, such as `1-8, 25-32`. A `!` entry drops
 * pages, so `!1` keeps every page but the first. For an exact reprint, export the original signature.
 */
page_range?: string | null, 
/**
 * Quarter turn applied to imported PDF source pages before placement (ignored for EPUB).
 */
source_rotation: SourceRotation, 
/**
 * Sheet orientation the calibration offsets were set on (`true` = portrait). Absent while
 * the sheet is not calibrated, or when it was calibrated before Quire recorded this. Kept in
 * the schema: a stored spec sent back, as to the imposition preview, must be accepted.
 */
calibrated_portrait?: boolean | null, };

export type SignaturePlan = { logical_pages: number, source_page_indices?: Array<number>, padded_pages: number, blank_pages: number, pages_per_sheet: number, front_flyleaf_pages: number, back_flyleaf_pages: number, leading_blank_pages: number, trailing_blank_pages: number, minimum_sheets: number, total_sheets: number, sheets_per_sig: Array<number>, };

export type MarkLine = { x1: number, y1: number, x2: number, y2: number, 
/**
 * Stroke width in PDF points.
 */
width_pt: number, 
/**
 * Whether the PDF applies `mark_line_style` dashing to this stroke.
 */
styled: boolean, };

export type MarkBox = { x: number, y: number, w: number, h: number, };

export type SheetMarksGeometry = { fold: Array<MarkLine>, trim: Array<MarkLine>, spine_bounds: Array<MarkLine>, collation: Array<MarkBox>, sewing_lines: Array<MarkLine>, sewing_dots: Array<MarkBox>, };

export type PlacedCellGeometry = { col: number, row: number, rotate_180: boolean, 
/**
 * `source_rotation` turn of this page (`-1` = 90° CCW, `0` = upright, `1` = 90° CW).
 */
quarter_turn: -1 | 0 | 1, 
/**
 * 1-based page number within the signature.
 */
label: number, 
/**
 * Placed page rectangle, already clipped to its cell.
 */
x: number, y: number, w: number, h: number, 
/**
 * Unclipped left edge (mm) of the placed page, creep included. `x` is this value clipped to
 * the cell, which hides the creep of pages that start at their spine fold.
 */
page_x: number, 
/**
 * Unclipped width (mm) of the placed page. `w` is this value clipped to the cell, so a page
 * that creeps across its spine fold has `w < page_w`.
 */
page_w: number, 
/**
 * Signed horizontal creep shift (mm) included in `page_x`: positive moves the page right.
 * Its magnitude is this page's creep toward its spine fold.
 */
creep_dx_mm: number, 
/**
 * Nesting index of this page's bifolium in its signature (`0` = outermost). It indexes
 * `ImpositionPreviewResult::bifolium_creep_mm`.
 */
bifolium: number, source_page: number | null, };

export type SheetGeometry = { sheet_w: number, sheet_h: number, cols: number, rows: number, margin: number, cells: Array<PlacedCellGeometry>, 
/**
 * Whole side is turned 180° in the PDF (`back_needs_180_rotation`).
 */
rotate_180: boolean, 
/**
 * Side translation in its upright frame, from `ImpositionSpec::side_offset_mm`.
 */
off_x: number, off_y: number, vertical_folds: Array<number>, horizontal_folds: Array<number>, marks: SheetMarksGeometry, };

export type SourceTurnSuggestion = { scale: number, turned_scale: number, };

export type SewingLayout = { spine_height_mm: number, station_centres_mm: Array<number>, tape_width_mm: number, };

export type CollationLayout = { spine_height_mm: number, first_centre_mm: number, step_mm: number, bar_height_mm: number, };

export type ImpositionSummary = { pages_per_sheet: number, spine_fold_layers: number, max_sewing_stations: number, back_needs_180: boolean, centerfold_is_back: boolean, vertical_fold_fracs: Array<number>, horizontal_fold_fracs: Array<number>, 
/**
 * True when placed pages leave less than `trim_min_margin_mm` to the sheet edge, so corner
 * trim marks would be omitted if `trim_marks` is enabled.
 */
trim_suppressed: boolean, trim_clearance_mm: number, trim_min_margin_mm: number, 
/**
 * True when neither head/tail spine tick has room to print (both trim edges lie within
 * `SPINE_TICK_DEAD_ZONE_MM` of the sheet edge), so `spine_bounds_marks` prints nothing.
 */
spine_bounds_suppressed: boolean, suggested_creep_mm: number, 
/**
 * Total creep (mm) the imposer applies to the innermost bifolium of the largest signature:
 * `creep_mm` in `manual` mode, the caliper-derived total in `auto` mode.
 */
effective_creep_mm: number, 
/**
 * Shift (mm) between two adjacent bifolia at `effective_creep_mm`.
 */
creep_step_mm: number, 
/**
 * Scale the imposer applies to the book's pages on this sheet and fold, as the PDF prints
 * them: `1.0` when they keep their own size. With mixed page sizes, the page that shrinks most.
 */
page_scale: number, 
/**
 * Room for one page in its cell on this sheet and fold (`ImpositionSpec::cell_available_mm`):
 * a page up to this size keeps its own size in Original scaling.
 */
page_room_width_mm: number, page_room_height_mm: number, source_turn_suggestion?: SourceTurnSuggestion | null, sewing_layout?: SewingLayout | null, collation_layout?: CollationLayout | null, };

export type SheetPresetFit = { name: string, width_mm: number, height_mm: number, };

export type PageFitFixes = { 
/**
 * The fold with the most pages per sheet, among those with fewer folds than this one, that
 * holds the page at its own size on this paper.
 */
format?: ImpositionFormat | null, 
/**
 * The smallest listed paper, in this sheet's orientation, that holds the page at its own size
 * with this fold.
 */
sheet?: SheetPresetFit | null, };

export type PreviewSheetTarget = "innermost" | "innermost_of_largest";

export type ImpositionPreviewQuery = { is_back?: boolean, sheet_in_sig?: number, sig_index?: number, logical_pages?: number | null, source_page_w_mm?: number | null, source_page_h_mm?: number | null, upright_source?: boolean, caliper_mm?: number | null, 
/**
 * Inner (gutter) margin of the typeset page. When set, the result reports `creep_excessive`
 * against it. Leave unset for imported PDFs, whose margins are unknown.
 */
margin_inner_mm?: number | null, 
/**
 * Adds `light_table` to the result: the queried sheet's front face with the other side seen
 * through the paper.
 */
include_light_table?: boolean, margin_outer_mm?: number | null, sheet_target?: PreviewSheetTarget | null, };

export type ThroughCellGeometry = { 
/**
 * 1-based page number within the signature.
 */
label: number, 
/**
 * The page is printed head-to-head (turned 180°) in its own side's upright frame.
 */
rotate_180: boolean, 
/**
 * Quarter turn of the page as seen through the paper: the back cell's `quarter_turn`,
 * negated, because the mirror reverses the sense of rotation.
 */
quarter_turn: -1 | 0 | 1, 
/**
 * Placed page rectangle, already clipped to its cell and mirrored left to right.
 */
x: number, y: number, w: number, h: number, source_page: number | null, };

export type LightTableGeometry = { 
/**
 * Front face of the sheet.
 */
front: SheetGeometry, 
/**
 * The other side's pages with neither side translated.
 */
back: Array<ThroughCellGeometry>, 
/**
 * The back's translation in its upright frame (`side_offset_mm(true)`).
 */
back_off_x: number, back_off_y: number, 
/**
 * Millimetres a back page moves right in this view per mm of `back_off_x`.
 */
shift_per_offset_x: number, 
/**
 * Millimetres a back page moves up in this view per mm of `back_off_y`.
 */
shift_per_offset_y: number, };

export type ImpositionPreviewResult = { sheet: SheetGeometry, light_table?: LightTableGeometry | null, plan: SignaturePlan, 
/**
 * Creep shift (mm) of every bifolium of the largest signature, outermost first. A placed
 * cell's `bifolium` indexes it.
 */
bifolium_creep_mm: Array<number>, summary: ImpositionSummary, 
/**
 * Warnings for the previewed spec that the query gave enough context to judge.
 */
structured_warnings: Array<StructuredWarning>, sig_index: number, sheet_index: number, };

export type PhysicalSplitSpec = { title: string, subtitle?: string, author_line?: string, node_ids: Array<NodeId>, include_toc?: boolean, toc?: TocPatch, };

export type VolumeEstimate = { volume_id: number, title: string, subtitle?: string | null, 
/**
 * Pattern producing the printed subtitle. Absent for literal text.
 */
subtitle_pattern?: string | null, author_line?: string | null, 
/**
 * Number of `NodeKind::Chapter` nodes assigned to this volume (matches `StructureReport.chapter_count` sums).
 */
chapter_count: number, 
/**
 * Total assigned reading-order nodes (including any FrontMatter / BackMatter).
 */
node_count: number, 
/**
 * Exact assigned content node IDs in reading order (preserves gapped/explicit splits).
 */
node_ids?: Array<NodeId>, word_count: number, first_node?: NodeId | null, last_node?: NodeId | null, 
/**
 * Literary containers spanned (e.g. `["Volume 1: Clown"]`, showing mid-volume splits clearly).
 */
literary_containers: Array<string>, 
/**
 * Layout-aware page estimate computed from actual trim, margins, font size, leading, and paragraph density.
 */
estimated_pages: number, estimated_spine_mm: number, 
/**
 * Pre-compile signature estimate from `estimated_pages` and this volume's imposition settings
 * so binders can inspect signature count and blank padding before running a full compile.
 */
estimated_signature_plan: SignaturePlan, warnings?: Array<string>, 
/**
 * Machine-readable counterpart to `warnings`.
 */
structured_warnings?: Array<StructuredWarning>, };

export type LeafSplitEstimate = { node_id: NodeId, 
/**
 * Partition-independent estimated pages for proportional bar widths.
 */
weight_pages: number, 
/**
 * Estimated pages this leaf occupies inside its draft physical book (`0` if unassigned).
 */
pages: number, 
/**
 * Outermost literary container ID, keyed by `NodeId` rather than title.
 */
group_id?: NodeId | null, group_title?: string | null, };

export type SplitSuggestionVolume = { first_node: NodeId, node_ids: Array<NodeId>, estimated_pages: number, title: string, subtitle?: string | null, };

export type SplitSuggestion = { target_pages: number, respect_containers: boolean, volumes: Array<SplitSuggestionVolume>, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, };

export type SplitPreviewReport = { dry_run: boolean, state_version: number, volumes: Array<VolumeEstimate>, leaves: Array<LeafSplitEstimate>, unassigned_node_ids?: Array<NodeId>, bounds: ContractBounds, suggestion?: SplitSuggestion | null, };

export type TocPreviewEntry = { node_id: NodeId, 
/**
 * Present when this TOC entry represents a user-added page (`list_in_contents: true`).
 */
added_page_id?: string | null, title: string, 
/**
 * Outline level (1..=3), the same level the compiled TOC indents the entry at.
 */
level: number, 
/**
 * 1-based page number in the physical volume.
 */
page: number, is_divider: boolean, exact: boolean, };

export type BookPageFacing = "none" | "blank" | "text";

export type BookPageInactiveReason = "divider_continued" | "divider_not_in_volume";

export type BookPageKey = { "kind": "front_blanks" } | { "kind": "title_page" } | { "kind": "contents_page" } | { "kind": "divider_page", node_id: NodeId, } | { "kind": "added_page", id: string, } | { "kind": "end_page" } | { "kind": "trailing_blanks" };

export type BookPageEntry = { key: BookPageKey, title: string, 
/**
 * For `DividerPage`: container `NodeKind` (`volume`/`part`/`book`); for `AddedPage`: `AddedPageKind`.
 */
subkind?: string | null, 
/**
 * Indentation level (`0` for front/end/blanks, `1..=2` for dividers and after-divider inserts).
 */
level: number, enabled: boolean, has_artwork: boolean, 
/**
 * The assigned artwork does not load, so the page prints its words and ornament instead.
 */
artwork_fallback?: boolean, 
/**
 * 1-based page number when printed (`None` when disabled or blank-count row).
 */
page?: number | null, 
/**
 * For `FrontBlanks` / `TrailingBlanks`: blank pages from the active `SignaturePlan`.
 */
blank_pages?: number | null, 
/**
 * For `FrontBlanks` / `TrailingBlanks`: configured flyleaves (`front_flyleaves`/`back_flyleaves`).
 */
flyleaves?: number | null, exact: boolean, facing: BookPageFacing, 
/**
 * Count of imported chapters running immediately after this row before the next book-page row.
 */
chapters_after: number, 
/**
 * Present when a configured row cannot print in this volume (for example an `after_divider`
 * insert whose container divider is continued from an earlier book or absent here).
 */
inactive_reason?: BookPageInactiveReason | null, };

export type BoilerplateCandidate = { node_id: NodeId, title: string, kind: NodeKind, word_count: number, reason: string, 
/**
 * True for a title page or half title from the source. Leaving out every listed node in one
 * go must leave this one alone: Quire leaves it out of a new book only because Quire can print
 * its own title page, and a user who puts it back wants it printed. The structure report
 * lists it only while it is out of every book.
 */
skip_in_bulk_exclusion: boolean, };

export type NodeSummary = { id: NodeId, kind: NodeKind, title: string, 
/**
 * Derived display/typeset title when `title` is empty (`DA-12`).
 */
display_title?: string | null, word_count: number, block_count: number, 
/**
 * Uppercased opening drop-cap letter of this node's first eligible paragraph.
 */
opening_letter?: string | null, 
/**
 * Whether this leaf chapter can merge into its immediately preceding leaf sibling (`DA-09`).
 */
can_merge_with_previous: boolean, children: Array<NodeSummary>, };

export type LiteraryMergeReport = { merged_node_id: NodeId, target_node_id: NodeId, 
/**
 * Original 1-based physical book number removed if merging emptied a volume (subsequent books renumber down by 1).
 */
removed_volume_id?: number | null, };

export type SplitChapterFact = { node_id: NodeId, 
/**
 * Stored title, empty for an untitled chapter.
 */
title: string, words: number, blocks: number, 
/**
 * `true` for a chapter the split created, `false` for a source chapter.
 */
created: boolean, };

export type SplitLiteraryResult = { state_version: number, nodes_created: number, nodes_retitled: number, 
/**
 * New chapters in reading order.
 */
created_node_ids: Array<NodeId>, 
/**
 * Chapters renamed from their own first block.
 */
retitled_node_ids: Array<NodeId>, 
/**
 * The first chapter the split changed, in reading order.
 */
first_affected_node_id: NodeId, 
/**
 * Every chapter the split changed, in reading order: each source chapter, then the
 * chapters cut from it.
 */
chapters: Array<SplitChapterFact>, };

export type SplitBlockKind = "heading" | "paragraph" | "scene_break";

export type ChapterBreakCandidate = { node_id: NodeId, block_index: number, block_kind: SplitBlockKind, heading_level?: number | null, centered: boolean, bold: boolean, 
/**
 * The title the split gives the chapter; empty for a scene break.
 */
title: string, 
/**
 * The block opens its chapter, so the split renames that chapter instead of adding one.
 */
retitles_opening: boolean, 
/**
 * Words of the chapter this candidate would open, up to the next available candidate.
 */
resulting_words: number, 
/**
 * The start of the text that would follow the title.
 */
preview_snippet: string, 
/**
 * Why the block cannot split, judged with every available candidate in its chapter.
 */
unavailable?: SplitChapterUnavailableReason | null, };

export type ChapterBreakNodeCount = { node_id: NodeId, candidates: number, };

export type ChapterBreakReport = { 
/**
 * Pass it to `split_at` as `expected_state_version`.
 */
state_version: number, 
/**
 * Every candidate found, listed or not.
 */
total_candidates: number, 
/**
 * More candidates were found than the report lists.
 */
truncated: boolean, 
/**
 * Chapters with at least one candidate, in reading order.
 */
by_node: Array<ChapterBreakNodeCount>, 
/**
 * Candidates in reading order, at most 5,000.
 */
candidates: Array<ChapterBreakCandidate>, };

export type StructureReport = { quire_version: string, source_kind: SourceKind, source_format?: SourceFormat | null, capabilities: ProjectCapabilities, pdf_source?: PdfSourceInfo | null, title: string, authors: Array<string>, language?: string | null, detected_language?: string | null, source_page_direction?: PageDirection | null, source_writing_mode?: SourceWritingMode | null, total_nodes: number, chapter_count: number, 
/**
 * The book is one long body chapter, or one that holds chapter labels, so splitting it at
 * chosen blocks is worth offering (`DA-09`).
 */
single_chapter_split_hint: boolean, 
/**
 * Content nodes omitted from every book, independent of the requested tree window.
 */
excluded_node_count: number, total_words: number, asset_count: number, asset_bytes: number, loaded_font_families: Array<string>, undo_depth: number, redo_depth: number, 
/**
 * What the next undo would change; absent when there is nothing to undo.
 */
undo_scope?: HistoryScope | null, 
/**
 * What the next redo would change; absent when there is nothing to redo.
 */
redo_scope?: HistoryScope | null, volumes: Array<VolumeEstimate>, 
/**
 * First excluded chapter to restore before each book's printed opener, keyed by volume ID.
 */
excluded_openers?: { [key in number]: NodeId }, boilerplate_candidates: Array<BoilerplateCandidate>, import_warnings?: Array<string>, structured_import_warnings?: Array<StructuredWarning>, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, tree_truncated: boolean, tree: Array<NodeSummary>, 
/**
 * Observable import structure normalization decision (`DA-12`), present for Markdown/DOCX/TXT imports.
 */
structure_decision?: StructureDecision | null, 
/**
 * Monotonic session state version at the time this structure report was built.
 */
state_version: number, 
/**
 * Last revision that could have changed text review targets.
 * Only `state_version` is valid for guarding a write.
 */
review_version: number, 
/**
 * Authoritative numeric validation ranges and defaults (`ContractBounds`).
 */
bounds: ContractBounds, };

export type TextAlign = "left" | "center" | "right";

export type TextFormat = "plain" | "markup";

export type BlockAlignPatch = "inherit" | "left" | "center" | "right";

export type PlainSpanKind = "footnote" | "ruby" | "line_break";

export type PlainInlineSpan = { kind: PlainSpanKind, start: number, end: number, annotation?: string | null, };

export type Inline = { "type": "text", "data": string } | { "type": "emphasis", "data": Array<Inline> } | { "type": "strong", "data": Array<Inline> } | { "type": "superscript", "data": string } | { "type": "subscript", "data": string } | { "type": "ruby", "data": { base: string, annotation: string, } } | { "type": "footnote", "data": Array<Inline> } | { "type": "line_break" };

export type SplitChapterUnavailableReason = "title_too_long" | "empty_chapter" | "at_chapter_start";

export type ReadableBlock = { index: number, kind: string, text: string, markup?: string | null, align?: TextAlign | null, heading_level?: number | null, inlines?: Array<Inline> | null, children?: Array<ReadableBlock> | null, list_items?: Array<Array<Inline>> | null, list_items_markup?: Array<string> | null, table_headers?: Array<Array<Inline>> | null, table_headers_markup?: Array<string> | null, table_rows?: Array<Array<Array<Inline>>> | null, table_rows_markup?: Array<Array<string>> | null, asset_id?: AssetId | null, caption?: string | null, alt?: string | null, 
/**
 * UTF-16 cue spans for footnotes, ruby annotations, and line breaks in `text`.
 */
plain_spans?: Array<PlainInlineSpan>, 
/**
 * Whether this top-level heading, paragraph, or scene break can start a new chapter as a
 * title point of `split_at`.
 */
can_split_chapter?: boolean, 
/**
 * Why this heading, paragraph, or scene break cannot start a new chapter when
 * `can_split_chapter` is `false`.
 */
split_chapter_unavailable_reason?: SplitChapterUnavailableReason | null, 
/**
 * The block opens its chapter, so splitting here renames the chapter from the block
 * instead of adding one.
 */
split_retitles_chapter?: boolean, 
/**
 * Whether this top-level block can stay as the first block of an untitled chapter, a
 * `split_at` point with `keep_block: true`.
 */
split_can_keep_block?: boolean, can_move_figure_down?: boolean, can_move_figure_up?: boolean, can_join_previous_paragraph?: boolean, };

export type ChapterSeamKind = "chapter" | "part" | "book";

export type ChapterNeighbor = { node_id: NodeId, title: string, 
/**
 * Derived display/typeset title when `title` is empty (`DA-12`).
 */
display_title?: string | null, 
/**
 * Whitespace-collapsed text nearest the seam: the tail of the last text block of a previous
 * chapter, the head of the first text block of a next one. `None` when it has no text.
 */
excerpt?: string | null, seam_kind: ChapterSeamKind, 
/**
 * The shown chapter can merge onto this one. Only a previous neighbor sets it, under the
 * rule `NodeSummary.can_merge_with_previous` reports.
 */
can_merge_up?: boolean, };

export type ChapterView = { node_id: NodeId, kind: NodeKind, title: string, 
/**
 * Derived display/typeset title when `title` is empty (`DA-12`).
 */
display_title?: string | null, word_count: number, total_blocks: number, blocks: Array<ReadableBlock>, state_version?: number, 
/**
 * The chapter before this one in manuscript order, when neighbors are requested.
 */
prev_neighbor?: ChapterNeighbor | null, 
/**
 * The chapter after this one in manuscript order, under the same rules as `prev_neighbor`.
 */
next_neighbor?: ChapterNeighbor | null, is_container?: boolean, chapter_position?: number | null, total_chapters?: number | null, };

export type EditBlockResult = { changed: boolean, state_version?: number, warnings?: Array<StructuredWarning>, };

export type SmartRule = "ellipsis" | "dashes" | "double_quotes" | "single_quotes" | "primes" | "hebrew" | "spaces";

export type ChangeOccurrence = { node_id: NodeId, 
/**
 * `None` means the node's title; `Some(idx)` means block index `idx`.
 */
block_index?: number | null, 
/**
 * 0-based index of this change among all matches in the item (`DiffSegment.ordinal`). A match
 * that is left out or stays as it is has its number too.
 */
ordinal: number, };

export type SampleWindow = { 
/**
 * Only this node's items.
 */
node_id?: NodeId, offset?: number, limit?: number, 
/**
 * Optional inclusive starting block index filter.
 */
block_start?: number | null, 
/**
 * Optional exclusive ending block index filter.
 */
block_end?: number | null, 
/**
 * Changes of the window's first item to leave out before the first one it lists.
 */
occurrence_offset?: number, };

export type DiffMark = { 
/**
 * Path from the sampled block to this text. Quotes and lists prefix the child index,
 * tables prefix row (0 for headers, 1-based body) and column. Remaining indices follow
 * inline children. Titles and captions add no inline indices.
 */
leaf?: Array<number>, start: number, end: number, };

export type DiffRun = { 
/**
 * Path from the sampled block, as in [`DiffMark::leaf`]. At a leaf the text has the leaf's
 * formatting and ruby reading, and two runs of one ruby in a row are two rubies. At an
 * emphasis, a note or the whole run of inlines it is plain text there.
 */
path: Array<number>, text: string, 
/**
 * A line break, which reads as a space.
 */
line_break?: boolean, };

export type DiffSegment = { text: string, after?: string, 
/**
 * Where `after` goes, in order, when it is not all text of the first leaf in `marks`. A result
 * of plain text also takes the place of a line break there without being listed.
 */
runs?: Array<DiffRun>, rule?: SmartRule, 
/**
 * 0-based occurrence index among all matches in the item.
 */
ordinal?: number | null, 
/**
 * Inclusive UTF-16 start offset in the item's full plain text.
 */
plain_start?: number | null, 
/**
 * Exclusive UTF-16 end offset in the item's full plain text.
 */
plain_end?: number | null, 
/**
 * Exact inline AST leaf positions touched by this change.
 */
marks?: Array<DiffMark>, 
/**
 * The change is too large to list whole. Its text, result, runs and marks stop after the first
 * characters, and `plain_end` is still where all of it ends.
 */
clipped?: boolean, };

export type SampleLocationKind = "title" | "paragraph" | "heading" | "blockquote" | "list" | "table" | "preformatted" | "caption" | "caption_override";

export type TypographyDiffSample = { node_id: NodeId, 
/**
 * `None` means the node's title; `Some(idx)` means block index `idx`.
 */
block_index?: number | null, 
/**
 * Semantic location kind of the changed item.
 */
location_kind: SampleLocationKind, before: string, after: string, 
/**
 * Changes in the whole item, or matches of a search. `segments` can list fewer of them when a
 * report would grow too large, always the next ones after `occurrence_offset`.
 */
count: number, 
/**
 * Changes of the item before the first one listed, which the window asked to leave out.
 */
occurrence_offset?: number, 
/**
 * Smart-typography rules that change this block.
 */
rules?: Array<SmartRule>, 
/**
 * The changes with word-aligned context; `before`/`after` are this flattened.
 */
segments?: Array<DiffSegment>, };

export type NodeMatchCount = { node_id: NodeId, 
/**
 * The title as it reads before this run. One that is long for the report ends in `…`.
 */
title: string, count: number, 
/**
 * `true` when this entry aggregates a literary container's subtree.
 * In that case, `own_count` excludes descendants and counts only this node's title and blocks.
 */
is_container: boolean, own_count?: number, };

export type ReplaceReport = { dry_run: boolean, 
/**
 * Every selected match in scope (titles included when asked), not only the sampled ones.
 */
matches: number, 
/**
 * The matches among them that the replacement changes. The others stay as they are, down to
 * formatting and line breaks. A search changes none, and the counts and samples below take
 * every match instead.
 */
replacements: number, affected_nodes: Array<NodeId>, 
/**
 * Changes per node (including container subtree sums when `is_container == true`), in reading order.
 */
by_node: Array<NodeMatchCount>, 
/**
 * The nodes whose title this run would leave blank, in reading order. A preview lists them, so
 * a reader can leave those changes out. The edit itself is refused while there is one.
 */
emptied_titles?: Array<NodeId>, 
/**
 * Changed items (titles and blocks) the sample window selects from.
 */
samples_total: number, 
/**
 * The changed items of the window. A report that grows too large ends before `limit`, and the
 * next window starts right after its last sample.
 */
samples: Array<TypographyDiffSample>, 
/**
 * Monotonic session state version at the time this report was produced.
 */
state_version: number, preceding_match_nodes?: number, };

export type RuleSamplePair = { before: string, after: string, };

export type NodeTypographyCount = { node_id: NodeId, 
/**
 * The title as it reads before this run. One that is long for the report ends in `…`.
 */
title: string, 
/**
 * Blocks changed (the title is not counted here).
 */
blocks: number, substitutions: number, 
/**
 * `true` when this entry aggregates a literary container's subtree.
 * In that case, `own_count` excludes descendants and counts only this node's title and blocks.
 */
is_container: boolean, own_count?: number, };

export type TypographyCleanReport = { dry_run: boolean, blocks_modified: number, titles_modified: number, 
/**
 * Every substitution the run makes (or would make), titles included.
 */
substitutions: number, 
/**
 * Substitutions per rule that ran.
 */
by_rule: { [key in SmartRule]?: number }, 
/**
 * First before/after substitution observed per active rule across the entire scope.
 */
first_sample_by_rule?: { [key in SmartRule]?: RuleSamplePair }, 
/**
 * Changed nodes (including container subtree sums when `is_container == true`) in reading order.
 */
by_node: Array<NodeTypographyCount>, 
/**
 * Changed items (titles and blocks) the sample window selects from.
 */
samples_total: number, 
/**
 * The changed items of the window. A report that grows too large ends before `limit`, and the
 * next window starts right after its last sample.
 */
samples: Array<TypographyDiffSample>, 
/**
 * Monotonic session state version at the time this report was produced.
 */
state_version: number, };

export type HistoryScope = { 
/**
 * `false` when the step creates, removes, or changes no literary node.
 */
affects_text: boolean, 
/**
 * Nodes the step creates, removes, or changes. Absent while `affects_text`: the whole book.
 */
node_ids?: Array<NodeId> | null, 
/**
 * Present when `node_ids` holds one node whose blocks keep their indices: the only block
 * indices whose content changes. Absent: any block of `node_ids` may change or shift.
 */
blocks?: Array<number> | null, };

export type UndoReport = { reverted_action: string, scope: HistoryScope, remaining_undo_depth: number, redo_depth: number, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, };

export type RedoReport = { reapplied_action: string, scope: HistoryScope, undo_depth: number, remaining_redo_depth: number, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, };

export type DpiSeverity = "ok" | "low" | "critical";

export type ImageRole = "illustration" | "title_page" | "divider_page" | "end_page" | "added_page" | "chapter_heading_ornament" | "title_page_ornament" | "divider_ornament" | "end_page_ornament" | "scene_break" | "drop_cap";

export type ImageHeldBy = "none" | "natural_dpi" | "page_height" | "minimum_size";

export type ImageDpiMark = { dpi: number, width_pct?: number | null, zoom?: number | null, severity_below: DpiSeverity, is_cap: boolean, };

export type ImageLimits = { dpi_marks: Array<ImageDpiMark>, column_width_mm: number, 
/**
 * Intrinsic SVG width and height used by the typesetter, in viewport units, not pixels.
 */
svg_viewport?: [number, number] | null, 
/**
 * Width and height of this plate's clip box after reserving its caption.
 */
plate_frame_mm?: [number, number] | null, 
/**
 * The other inline height ceiling while adding or removing a caption.
 * Omitted when neither ceiling can constrain this illustration.
 */
width_pct_caption_toggle?: number | null, width_pct_page_height?: number | null, width_pct_minimum?: number | null, min_width_mm: number, held_by: ImageHeldBy, visible_px?: number | null, };

export type ImageOccurrenceCaption = { 
/**
 * Stable key matching `ImageSpec::occurrence_caption_overrides` (`"{node_id}:{block_index}"`,
 * or `"{node_id}:{outer}.{inner}"` inside nested blockquotes).
 */
occurrence_key: string, node_id: NodeId, block_index: number, node_title: string, source_caption?: string | null, caption_override?: string | null, effective_caption?: string | null, 
/**
 * A caption can change the printed size of one use of a shared image.
 */
effective_dpi?: number | null, severity?: DpiSeverity | null, 
/**
 * Supplied only for a use whose geometry differs from the representative figure.
 */
limits?: ImageLimits | null, effective_width_percent?: number | null, };

export type RasterOverflow = { width_px: number, height_px: number, max_pixels: number, };

export type ImageDiagnostic = { role: ImageRole, 
/**
 * The divider page's container, or the chapter whose override sets a drop-cap initial.
 */
node_id?: NodeId | null, 
/**
 * The added page's stable ID when `role == ImageRole::AddedPage`.
 */
added_page_id?: string | null, 
/**
 * Reading-order literary node IDs where this book illustration is referenced.
 */
used_in_node_ids?: Array<NodeId>, 
/**
 * The in-volume occurrence used for the DPI, page and geometry below.
 */
occurrence_key?: string | null, 
/**
 * Every figure occurrence of this illustration in reading order with its own caption.
 */
occurrences?: Array<ImageOccurrenceCaption>, asset_id: AssetId, mime: string, 
/**
 * A failed decode stays visible in the gallery even when the image is hidden from print.
 */
unreadable?: boolean, size_bytes: number, width_px?: number | null, height_px?: number | null, placement: ImagePlacement, grayscale: boolean, contrast: number, brightness: number, width_percent: number, cap_to_natural_size: boolean, 
/**
 * In the illustration inventory, this asset is included by set_image_dpi_caps.
 */
dpi_cap_eligible?: boolean, rotation: ImageRotation, alignment: ImageAlignment, plate_fit: PageArtworkFit, zoom: number, offset_x: number, offset_y: number, caption_override?: string | null, 
/**
 * The caption the image carries from its source: its own caption, else a paired
 * figure-caption paragraph. `caption_override` replaces or hides it in print.
 */
source_caption?: string | null, effective_dpi?: number | null, 
/**
 * Printed width as a percentage of the body column for inline illustrations, after
 * the natural-size cap and the page-height budget. Below `width_percent` when either applies.
 */
effective_width_percent?: number | null, severity: DpiSeverity, note?: string | null, 
/**
 * Export filename written by `"Download all"` (`export_book_assets_zip`), populated by
 * `inspect_images` for book illustrations.
 */
export_name?: string | null, 
/**
 * One-based page of the lowest-resolution use, or the first use for equal resolutions.
 */
page?: number | null, 
/**
 * DPI limit marks and column/page-height geometry ceilings, populated for
 * book illustrations.
 */
limits?: ImageLimits | null, 
/**
 * Non-fatal operation warnings (for example undo history budget exceeded on asset replace).
 */
warnings?: Array<string>, 
/**
 * Machine-readable counterpart to `warnings`.
 */
structured_warnings?: Array<StructuredWarning>, raster_overflow?: RasterOverflow | null, };

export type AssetBatchRowStatus = "matched" | "unchanged" | "too_large" | "unreadable" | "ambiguous" | "unmatched";

export type AssetBatchRow = { index: number, 
/**
 * Sanitized display filename (control and bidi-control chars stripped, capped at 128 chars).
 */
filename: string, status: AssetBatchRowStatus, matched_asset_id?: AssetId | null, matched_export_name?: string | null, 
/**
 * The export stem can move to another asset after reordering or a format change.
 * Ask for explicit selection before replacing this match.
 */
review_target?: boolean, size_bytes: number, 
/**
 * Signed byte delta (`new_bytes - existing_bytes`) for `matched` rows, else `0`.
 */
size_delta_bytes: number, width_px?: number | null, height_px?: number | null, dpi_before?: number | null, severity_before?: DpiSeverity | null, dpi_after?: number | null, severity_after?: DpiSeverity | null, mime?: string | null, raster_overflow?: RasterOverflow | null, };

export type AssetBatchFileRange = { filename: string, mime?: string | null, byte_offset: number, byte_len: number, declared_size_bytes?: number | null, };

export type AssetBatchStageReport = { batch_id: string, volume_id: number, state_version: number, source_zip_name?: string | null, total_files: number, matched_count: number, unchanged_count: number, too_large_count: number, unreadable_count: number, ambiguous_count: number, unmatched_count: number, unmatched_omitted: number, 
/**
 * Remaining archive-wide budget in bytes for required uncompressed content.
 * Automatic fallback fonts are optional and can vary by host.
 */
project_headroom_bytes: number, 
/**
 * Signed change in required uncompressed bytes, including replacement metadata.
 */
projected_delta_bytes: number, 
/**
 * Additional bytes over the project.json or total limit for all matched rows.
 */
over_limit_bytes: number, rows: Array<AssetBatchRow>, };

export type AssetBatchDpi = { asset_id: AssetId, dpi_before?: number | null, severity_before?: DpiSeverity | null, dpi_after?: number | null, severity_after?: DpiSeverity | null, };

export type AssetBatchSelectionReport = { batch_id: string, state_version: number, 
/**
 * Signed change in required uncompressed bytes, including replacement metadata.
 */
projected_delta_bytes: number, 
/**
 * Additional bytes over the project.json or total limit for the selected rows.
 */
over_limit_bytes: number, 
/**
 * Every matched illustration of the batch, selected or not, in the order of its rows.
 */
dpi: Array<AssetBatchDpi>, };

export type AssetBatchApplyReport = { replaced_count: number, replaced_asset_ids: Array<AssetId>, diagnostics: Array<ImageDiagnostic>, state_version: number, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, };

export type TocPatch = { enabled?: boolean, 
/**
 * TOC heading (default: `'Contents'`).
 */
title?: string, style?: TocStyle, depth?: number, };

export type ChapterOverridePatch = { leading_delta_pt?: number, tracking_em?: number, drop_cap_asset?: AssetId | null, };

export type TypographyPatch = { 
/**
 * Page trim width in mm.
 */
trim_width_mm?: number, 
/**
 * Page trim height in mm.
 */
trim_height_mm?: number, 
/**
 * Spine gutter margin in mm (default: 18).
 */
margin_inner_mm?: number, 
/**
 * Fore-edge margin in mm (default: 14).
 */
margin_outer_mm?: number, 
/**
 * Top margin in mm (default: 16).
 */
margin_top_mm?: number, 
/**
 * Bottom margin in mm (default: 18).
 */
margin_bottom_mm?: number, 
/**
 * `fit_sheet` sizes the page to the sheet and fold, keeping the margins' proportions.
 * A typed trim sets `fixed`.
 */
page_size?: PageSizeMode, font_family?: string, font_size_pt?: number, 
/**
 * Exact baseline-to-baseline leading in pt (default: 13.5).
 */
leading_pt?: number, indent_em?: number, 
/**
 * Book language as a BCP-47 tag (`null` uses the manuscript's own language).
 */
language?: string | null, 
/**
 * Base horizontal text direction (`"ltr"` or `"rtl"`).
 */
text_direction?: TextDirection, 
/**
 * Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
 * Kept synchronized with `imposition.page_direction`.
 */
page_direction?: PageDirection, 
/**
 * Controls how chapters start: `"recto"` (odd page), `"next_page"`, or `"same_page"`.
 */
chapter_start?: ChapterStart, 
/**
 * Vertical padding in mm before chapters when `chapter_start='same_page'` (default: 12).
 */
chapter_break_space_mm?: number, 
/**
 * Top sink above chapter heading on fresh pages in mm (default: 14).
 */
chapter_top_space_mm?: number, chapter_heading_style?: ChapterHeadingStyle, 
/**
 * Optional display font family for chapter headings, dividers, and Contents title (`null` matches body font).
 */
chapter_heading_font?: string | null, 
/**
 * Optional monospace font family for preformatted text (`null` matches body font).
 */
monospace_font?: string | null, chapter_title_size_pt?: number, chapter_title_case?: TextCase, chapter_title_tracking_em?: number, 
/**
 * Second ink `#RRGGBB` (`null` prints black).
 */
accent_color?: string | null, accent_targets?: AccentTargetsPatch, chapter_label_mode?: ChapterLabelMode, 
/**
 * Word before the chapter number (`null` uses the book language's word).
 */
chapter_label_text?: string | null, opening_lead_in?: OpeningLeadIn, opening_lead_in_words?: number, opening_lead_in_style?: OpeningLeadInStyle, chapter_ornament_gap_mm?: number, chapter_after_space_mm?: number, 
/**
 * Optional custom ornament image asset printed above, below, or behind chapter headings
 * (`null` clears).
 */
chapter_heading_ornament_asset?: AssetId | null, 
/**
 * Placement of `chapter_heading_ornament_asset` relative to chapter headings.
 */
chapter_heading_ornament_position?: ChapterHeadingOrnamentPosition, 
/**
 * Height in mm for custom chapter-heading ornament image (default `8`).
 */
chapter_heading_ornament_height_mm?: number, 
/**
 * Ornament opacity when its position is `behind`.
 */
chapter_heading_ornament_opacity?: number, include_title_page?: boolean, justify?: boolean, hyphenate?: boolean, widow_orphan_control?: boolean, running_headers?: boolean, page_number_position?: PageNumberPosition, page_number_size_pt?: number, page_number_start?: PageNumberStart, page_number_first?: number, running_head_size_pt?: number, running_head_case?: TextCase, running_head_italic?: boolean, running_head_tracking_em?: number, running_head_recto?: RunningHeadRecto, 
/**
 * Shorthand for `toc.enabled`. Both values must agree.
 */
include_toc?: boolean, 
/**
 * Partial TOC update. Omitted fields keep their current values.
 */
toc?: TocPatch, scene_break_glyph?: string, scene_break_asset?: AssetId | null, 
/**
 * Height in mm for custom scene-break ornament image (`4..=35`; default `10`).
 */
scene_break_height_mm?: number, 
/**
 * Optional volume metadata updates (applied to the PhysicalBook's title page & headers).
 */
title?: string, subtitle?: string | null, author_line?: string | null, 
/**
 * Full-page custom artwork replacing the auto-generated Title page (`null` clears).
 */
title_page_asset?: AssetId | null, 
/**
 * Partial framing patch (`fit`, `rotation`, `zoom`, `offset_x`, `offset_y`) for `title_page_asset`.
 */
title_page_framing?: PageArtworkFramingPatch, 
/**
 * Ornament and rule printed with the words of the Title page.
 */
title_page_ornament?: PageOrnamentPatch, 
/**
 * Map of container `NodeId` -> full-page custom divider artwork (`null` clears that divider).
 */
divider_page_assets?: Record<string, AssetId | null>, 
/**
 * Map of container `NodeId` -> partial framing patch (`null` resets that divider's framing).
 */
divider_page_framings?: Record<string, PageArtworkFramingPatch | null>, 
/**
 * Ornament and rule printed with every divider title that has no full-page artwork.
 */
divider_ornament?: PageOrnamentPatch, 
/**
 * Toggle optional End-of-Volume / Colophon closing page.
 */
include_end_page?: boolean, end_page_title?: string | null, end_page_subtitle?: string | null, end_page_asset?: AssetId | null, 
/**
 * Partial framing patch (`fit`, `rotation`, `zoom`, `offset_x`, `offset_y`) for `end_page_asset`.
 */
end_page_framing?: PageArtworkFramingPatch, 
/**
 * Ornament and rule printed with the words of the End-of-Volume page.
 */
end_page_ornament?: PageOrnamentPatch, 
/**
 * Replaces the volume's ordered list of user-added single-page binder inserts.
 */
added_pages?: Array<AddedPage>, drop_cap?: DropCapStyle, 
/**
 * Clears all existing `chapter_overrides` before applying any new entries below.
 */
clear_chapter_overrides?: boolean, 
/**
 * Per-chapter nudges merged into `layout.chapter_overrides` (`null` removes an entry; omitted fields keep prior values).
 */
chapter_overrides?: Record<string, ChapterOverridePatch | null>, 
/**
 * Per-chapter block indices kept attached to the following block (`null` or `[]` clears that node).
 */
keep_with_next_blocks?: Record<string, Array<number> | null>, };

export type SewingMarksPatch = { mode?: SewingMarksMode, 
/**
 * Total sewing stations along the spine (`2..=12`; outer 2 are kettle stitches).
 */
stations?: number, 
/**
 * Head and tail inset (mm) from the trimmed page edges to the outer kettle-stitch marks (`2..=60`).
 */
margin_mm?: number, 
/**
 * Linen sewing tape width (mm); `0` prints single holes, `>0` prints paired holes straddling each tape (`0..=25`).
 */
tape_width_mm?: number, style?: SewingMarkStyle, };

export type ImpositionPatch = { 
/**
 * Print sheet width in mm (A4 landscape default: 297).
 */
sheet_width_mm?: number, 
/**
 * Print sheet height in mm (A4 landscape default: 210).
 */
sheet_height_mm?: number, 
/**
 * Folding layout: folio (2-up, 4 pp/sheet), quarto (4-up, 8 pp/sheet), octavo (8-up, 16 pp/sheet), or sextodecimo (16-up, 32 pp/sheet).
 */
format?: ImpositionFormat, 
/**
 * Folded sheets per signature (default: 4).
 */
sheets_per_signature?: number, balance_signatures?: boolean, 
/**
 * Use the same sheet count for every signature. Added pages follow `blank_placement`.
 */
uniform_signatures?: boolean, 
/**
 * Explicit non-empty sheets-per-signature list (e.g. `[4, 4, 3]`); pass `null` to return to automatic signatures.
 */
custom_signatures?: Array<number> | null, flip_edge?: FlipEdge, 
/**
 * Duplex interleaving or single-sided manual duplex output order.
 */
duplex_mode?: DuplexMode, 
/**
 * Reverse back-side order for `manual_duplex` / `backs_only` paper re-feeding.
 */
reverse_manual_backs?: boolean, 
/**
 * Total inward creep compensation (mm) from outermost to innermost bifolium (`0..=15`).
 */
creep_mm?: number, 
/**
 * `manual` applies `creep_mm`; `auto` derives the total creep from `paper_caliper_mm` and the largest signature.
 */
creep_mode?: CreepMode, 
/**
 * Duplex back-side horizontal registration offset (mm) measured upright on BACK (`-25..=25`).
 */
back_offset_x_mm?: number, 
/**
 * Duplex back-side vertical registration offset (mm) measured upright on BACK (`-25..=25`).
 */
back_offset_y_mm?: number, 
/**
 * Whole-print horizontal correction (mm), `+` moves right on the front (`-5..=5`).
 */
print_offset_x_mm?: number, 
/**
 * Whole-print vertical correction (mm), `+` moves up (`-5..=5`).
 */
print_offset_y_mm?: number, 
/**
 * Marks the printer position checked. Setting offsets alone never does.
 */
printer_checked?: boolean, 
/**
 * Page inset from the sheet edge (mm), applied before the print correction moves
 * either side. Marks can print in it.
 */
sheet_margin_mm?: number, 
/**
 * `'original'` prints 1:1 (shrinking only if oversized); `'fit'` scales proportionally to fill each cell.
 */
scaling_mode?: ScalingMode, 
/**
 * Hug spine/head folds or center each page in its cell.
 */
page_positioning?: PagePositioning, fold_marks?: boolean, trim_marks?: boolean, collation_marks?: boolean, 
/**
 * Print subtle head/tail boundary ticks on the outer spine fold.
 */
spine_bounds_marks?: boolean, 
/**
 * Ink tone for bindery marks (`black`, `dark_gray`, `light_gray`).
 */
mark_tone?: MarkTone, 
/**
 * Stroke pattern for fold, trim, and spine-bound lines (`solid`, `dashed`, `dotted`).
 */
mark_line_style?: MarkLineStyle, 
/**
 * Kettle-stitch and needle-station piercing guides along the signature fold.
 */
sewing_marks?: SewingMarksPatch, 
/**
 * Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
 * Kept synchronized with `layout.page_direction`.
 */
page_direction?: PageDirection, 
/**
 * Where printer padding blank pages are placed relative to text.
 */
blank_placement?: BlankPlacement, 
/**
 * Extra blank endleaves (1 leaf = 2 pages) before the first page (`0..=8`).
 */
front_flyleaves?: number, 
/**
 * Extra blank endleaves (1 leaf = 2 pages) after the last page (`0..=8`).
 */
back_flyleaves?: number, 
/**
 * Rebuild signatures from a 1-based page selection; `!N` entries drop pages. Pass `null`
 * for all pages.
 */
page_range?: string | null, 
/**
 * Quarter turn for imported PDF source pages (ignored for EPUB projects).
 */
source_rotation?: SourceRotation, 
/**
 * Single leaf thickness in mm (80gsm default: `0.105`; `0.04..=0.4`).
 */
paper_caliper_mm?: number, };

export type TrimPresetFit = { preset: TrimPreset, width_mm: number, height_mm: number, 
/**
 * `ImpositionSummary::page_scale` for this volume with this page size.
 */
page_scale: number, };

export type MarginsHeld = { 
/**
 * Inner and outer.
 */
horizontal: boolean, 
/**
 * Top and bottom.
 */
vertical: boolean, 
/**
 * The text block size the held margins leave.
 */
text_mm: number, };

export type SettingFields = { typography: Array<keyof TypographyPatch>, imposition: Array<keyof ImpositionPatch>, };

export type VolumeChapterRef = { id: NodeId, kind: NodeKind, label: string, };

export type VolumeSettingsView = { volume_id: number, title: string, subtitle?: string | null, author_line?: string | null, chapter_count: number, node_count: number, toc: TocConfig, layout: LayoutSpec, imposition: ImpositionSpec, paper_caliper_mm: number, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, 
/**
 * Precomputed imposition geometry summary so UI controls read engine truth directly.
 */
imposition_summary: ImpositionSummary, 
/**
 * Every `TrimPreset` with the scale it would print at on this sheet and fold. Empty for PDF
 * projects, whose page size is the source's.
 */
trim_presets: Array<TrimPresetFit>, 
/**
 * For a manuscript whose page this sheet and fold shrink: the smaller fold and the listed
 * paper that would print it at its own size.
 */
page_fit_fixes?: PageFitFixes | null, 
/**
 * Signature plan of the compiled book under the current imposition, from the compiled page
 * count. A PDF project always has one (its source page count is exact); an EPUB volume has
 * `None` until it is compiled, and callers then fall back to the estimate.
 */
compiled_signature_plan?: SignaturePlan | null, 
/**
 * Spine thickness for `compiled_signature_plan` at the current paper caliper.
 */
compiled_spine_mm?: number | null, 
/**
 * The compiled book's diagnostics warnings with the imposition-dependent ones (page range,
 * custom signatures, spine, oversize) refreshed for the current imposition. Same presence rule
 * as `compiled_signature_plan`; callers replace their compiled warnings with this list.
 */
compiled_warnings?: Array<string> | null, compiled_structured_warnings?: Array<StructuredWarning> | null, 
/**
 * DPI inspection of the volume's layout artwork (title, divider and end pages, scene-break
 * ornament, drop-cap initials), available before a compile. Empty for PDF projects.
 */
artwork_diagnostics?: Array<ImageDiagnostic>, 
/**
 * Viewport units for assigned SVG pages without a printed occurrence in this volume.
 */
unprinted_page_svg_viewports?: { [key in AssetId]: [number, number] }, 
/**
 * Entries the volume's TOC lists at its depth, with each divider's and chapter's start page:
 * exact once the volume is compiled, estimated before. Listed whether or not the TOC is
 * enabled. Empty for PDF projects.
 */
toc_preview?: Array<TocPreviewEntry>, 
/**
 * Every printable content node in this volume in reading order, with its resolved display
 * label, so chapter-anchor pickers never depend on paginated sidebar trees or duplicate core
 * eligibility rules. Empty for PDF projects.
 */
page_number_chapters?: Array<VolumeChapterRef>, 
/**
 * Authoritative numeric validation ranges and defaults (`ContractBounds`).
 */
bounds: ContractBounds, 
/**
 * The settings that differ from this book's defaults, by `set_typography` and
 * `set_imposition` patch field. `reset_settings` puts them back.
 */
non_default: SettingFields, 
/**
 * The smallest page width the current margins allow: inner + outer + the 20 mm text block.
 */
page_floor_width_mm: number, 
/**
 * The smallest page height the current margins allow: top + bottom + the 20 mm text block.
 */
page_floor_height_mm: number, 
/**
 * For a Fit page whose margins sit below their share to leave the 20 mm text block: the
 * pairs held. Absent while every margin keeps its share or the page is fixed.
 */
margins_held?: MarginsHeld | null, 
/**
 * Effective vertical gap (mm) emitted between same-page chapters after applying the core floor.
 */
effective_chapter_break_space_mm: number, 
/**
 * Resolved title, subtitle, and author lines printed on the generated title page.
 */
title_page_lines?: TitlePageLines | null, 
/**
 * Resolved end-page heading/subtitle lines and localized core defaults.
 */
end_page_lines?: EndPageLines | null, 
/**
 * What sets this volume's language. Absent for PDF projects.
 */
language?: BookLanguage | null, 
/**
 * The words the chapter label line prints around its numeral when no label text is set,
 * in the book's language.
 */
default_chapter_label: ChapterLabelWord, 
/**
 * Contents heading printed while `toc.title` is the default, in the book's language.
 */
default_toc_title: string, 
/**
 * Ordered sequence of book pages (front blanks, title, contents, dividers, added pages, end,
 * trailing blanks) in physical book order. Empty for PDF projects.
 */
book_pages?: Array<BookPageEntry>, 
/**
 * Monotonic session state version at the time this settings view was built.
 */
state_version: number, };

export type TypographyPreviewReport = { volume_id: number, state_version: number, before_pages: number, after_pages: number, delta_pages: number, before_sheets: number, after_sheets: number, delta_sheets: number, before_blanks: number, after_blanks: number, estimated_spine_mm: number, estimated_signature_plan: SignaturePlan, book_pages: Array<BookPageEntry>, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, };

export type NudgeAction = { node_id: NodeId, title: string, before_trailing_lines: number, leading_delta_pt: number, tracking_em: number, resolved: boolean, };

export type NudgeReport = { dry_run: boolean, volume_id: number, before_pages: number, after_pages: number, before_short_trailing: number, after_short_trailing: number, before_sheets: number, after_sheets: number, actions: Array<NudgeAction>, warnings?: Array<string>, structured_warnings?: Array<StructuredWarning>, 
/**
 * Monotonic session state version at the time this report was produced.
 */
state_version: number, };

export type ChapterMetrics = { node_id: NodeId, title: string, start_page: number, end_page: number, page_span: number, 
/**
 * Exact count of body text lines laid out on this chapter's final page.
 */
trailing_lines: number, 
/**
 * Fraction of body text height filled on this chapter's final page (0.0..=1.0).
 */
trailing_fill_ratio: number, 
/**
 * Uppercased opening drop-cap letter of this chapter's first eligible paragraph.
 */
opening_letter?: string | null, };

export type ShortTrailingPage = { node_id: NodeId, title: string, page: number, trailing_lines: number, trailing_fill_ratio: number, 
/**
 * Union of the trailing lines on `page`, as fractions of the page.
 */
bounds?: LineBounds | null, };

export type BreakIssueKind = "widow" | "orphan";

export type LineBounds = { left: number, top: number, width: number, height: number, };

export type FolioMark = { page: number, bounds: LineBounds, };

export type WidowOrphanIssue = { page: number, kind: BreakIssueKind, snippet: string, 
/**
 * Chapter node owning this page.
 */
node_id?: NodeId | null, 
/**
 * Block index inside `node_id` matching the stranded line.
 */
block_index?: number | null, bounds?: LineBounds | null, };

export type SpecialPageKind = "title_page" | "contents_page" | "divider_page" | "added_page" | "end_page";

export type SpecialPageMarker = { kind: SpecialPageKind, page: number, node_id?: NodeId, added_page_id?: string | null, title: string, };

export type WarningCode = "trim_marks_suppressed" | "mixed_size_marks_suppressed" | "spine_bounds_suppressed" | "back_marks_clipped" | "sewing_tape_ignored" | "page_sides_swapped" | "creep_limited" | "creep_clips_page" | "back_page_clipped" | "sewing_marks_suppressed" | "pages_scaled_down" | "inner_gutter_narrow" | "outer_margins_narrow" | "narrow_text_column" | "margins_held_for_text" | "missing_glyphs" | "creep_excessive" | "page_range_applied" | "page_range_invalid" | "custom_signatures_mismatch" | "uniform_signature_padding" | "empty_signature_pass" | "sheet_orientation_mismatch" | "calibration_sheet_turned" | "printer_not_checked" | "spine_thick" | "collation_marks_dense" | "collation_marks_obscured" | "vertical_writing_fallback" | "static_index_pages" | "line_overflow" | "text_outside_trim" | "chapter_folio_overlap" | "source_pdf_damaged" | "mixed_page_sizes" | "dropped_content" | "general";

export type OverflowSide = "left" | "right";

export type ClipSide = "front" | "back" | "both";

export type ImpositionShiftField = "print_offset_x_mm" | "print_offset_y_mm" | "back_offset_x_mm" | "back_offset_y_mm";

export type PageRangeErrorKind = "out_of_bounds" | "too_many_pages" | "invalid" | "empty";

export type SystemFontSkipReason = "restricted_license" | "too_large";

export type TypstFontSkipReason = "license_not_editable" | "system_fonts_excluded" | "too_large";

export type ImportSplitRule = "single_chapter" | "markdown_parts_and_chapters" | "markdown_h1_chapters" | "markdown_h2_chapters" | "plain_text_hash_headings" | "html_headings" | "docx_quire_styles" | "docx_parts_and_chapters" | "docx_h1_chapters" | "docx_h2_chapters" | "epub_toc_parts_and_chapters" | "epub_toc_chapters" | "epub_spine_files";

export type SignatureMargin = { signature: number, page: number, inner_mm: number, uses_outer: boolean, };

export type WarningDetail = { "kind": "trim_marks_suppressed" } | { "kind": "mixed_size_marks_suppressed", trim: boolean, spine: boolean, } | { "kind": "spine_bounds_suppressed", head: boolean, tail: boolean, } | { "kind": "back_page_clipped", side: ClipSide, horizontal: boolean, vertical: boolean, hidden_signatures: Array<number>, 
/**
 * The fields to move toward zero to shrink the clip. Older payloads leave it empty.
 */
fields: Array<ImpositionShiftField>, 
/**
 * Only the page box is known, not where the page prints (an imported PDF, or a book
 * not yet typeset). Its blank margins usually take the clip, so unless a whole page
 * is hidden the warning is a note. Older payloads count.
 */
ink_unknown: boolean, } | { "kind": "creep_clips_page", loss_mm: number, hidden_signatures: Array<number>, } | { "kind": "creep_limited", required_mm: number, applied_mm: number, } | { "kind": "page_sides_swapped" } | { "kind": "sewing_tape_ignored" } | { "kind": "back_marks_clipped", side: ClipSide, fold: boolean, trim: boolean, sewing: boolean, 
/**
 * Spine ticks and collation bars print only on the outer front.
 */
spine_bounds: boolean, collation: boolean, 
/**
 * The fields to move toward zero to shrink the clip. Older payloads leave it empty.
 */
fields: Array<ImpositionShiftField>, } | { "kind": "sewing_marks_suppressed" } | { "kind": "pages_scaled_down", page_w_mm: number, page_h_mm: number, cell_w_mm: number, cell_h_mm: number, format?: ImpositionFormat | null, scale_percent?: number | null, } | { "kind": "inner_gutter_narrow", inner_mm: number, spine_mm: number, recommended_mm: number, } | { "kind": "printed_gutter_narrow", inner_mm: number, spine_mm: number, recommended_mm: number, signature_margins: Array<SignatureMargin>, } | { "kind": "outer_margins_narrow", outer_mm: number, top_mm: number, bottom_mm: number, min_mm: number, } | { "kind": "narrow_text_column", measure_em: number, min_em: number, 
/**
 * The body size the measure is counted in.
 */
font_size_pt: number, 
/**
 * About how many letters a line holds, at `LETTERS_PER_EM`.
 */
letters: number, } | { "kind": "margins_held_for_text", horizontal: boolean, vertical: boolean, 
/**
 * The text block size the held margins leave.
 */
text_mm: number, } | { "kind": "missing_glyphs", distinct_count: number, samples: string, } | { "kind": "fallback_font_used", family: string, sample: string, } | { "kind": "font_fallback", requested_font: string, loaded_fonts: string, } | { "kind": "body_font_no_coverage", font_family: string, } | { "kind": "chapter_heading_font_fallback", requested_font: string, } | { "kind": "chapter_heading_font_missing_glyphs", font_family: string, count: number, samples: string, } | { "kind": "drop_cap_font_fallback", requested_font: string, } | { "kind": "monospace_font_fallback", requested_font: string, } | { "kind": "monospace_font_missing_glyphs", font_family: string, count: number, samples: string, } | { "kind": "monospace_font_not_fixed_pitch", font_family: string, } | { "kind": "preformatted_without_monospace_font" } | { "kind": "preformatted_lines_exceed_measure", count: number, widest_mm: number, measure_mm: number, 
/**
 * Text from the widest affected line on the reported page.
 */
sample?: string | null, } | { "kind": "running_head_truncated", count: number, sample: string, } | { "kind": "drawn_small_caps", font_family: string, } | { "kind": "chapter_title_exceeds_sink", count: number, sample_title: string, title_height_mm: number, sink_mm: number, } | { "kind": "chapter_leading_limited", node_id: number, requested_pt: number, effective_pt: number, } | { "kind": "heading_ornament_not_faded", role: ImageRole, asset_id: string, } | { "kind": "preset_unknown_enum_value", field: string, value: string, } | { "kind": "drop_cap_skipped", node_id: number, asset_id: string, } | { "kind": "drop_cap_cursive_skipped" } | { "kind": "verse_paragraphs_set", count: number, } | { "kind": "font_missing_style_face", font_family: string, italic: boolean, } | { "kind": "unreadable_layout_asset", role: ImageRole, asset_id: string, letter?: string | null, } | { "kind": "creep_excessive", creep_mm: number, margin_inner_mm: number, } | { "kind": "caliper_preview_only", caliper_mm: number, min_mm: number, max_mm: number, } | { "kind": "page_range_duplicates", duplicate_count: number, sample_pages: Array<number>, } | { "kind": "page_range_selection", selected_pages: number, total_pages: number, reordered: boolean, only_blank: boolean, } | { "kind": "page_range_invalid", reason: PageRangeErrorKind, limit?: number | null, } | { "kind": "custom_signatures_short", requested_sheets: number, needed_sheets: number, } | { "kind": "custom_signatures_extra", requested_sheets: number, extra_sheets: number, extra_blank_pages: number, needed_sheets: number, } | { "kind": "uniform_signature_padding", extra_sheets: number, extra_blank_pages: number, } | { "kind": "empty_signature_pass", signature: number, backs_only: boolean, additional_signatures?: Array<number>, } | { "kind": "blank_signature_selection", signatures: Array<number>, } | { "kind": "sheet_orientation_mismatch", format: ImpositionFormat, sheet_w_mm: number, sheet_h_mm: number, page_w_mm: number, page_h_mm: number, } | { "kind": "calibration_sheet_turned", calibrated_portrait: boolean, } | { "kind": "printer_not_checked" } | { "kind": "spine_thick", spine_mm: number, limit_mm: number, is_pdf: boolean, } | { "kind": "printed_spine_thick", spine_mm: number, limit_mm: number, is_pdf: boolean, } | { "kind": "collation_marks_dense", signatures: number, threshold: number, } | { "kind": "collation_marks_obscured", signatures: Array<number>, } | { "kind": "vertical_writing_fallback", right_bound: boolean, } | { "kind": "long_word", node_id: number, block_index: number, sample: string, } | { "kind": "missing_space", node_id: number, block_index: number, sample: string, } | { "kind": "static_index_pages", node_id: number, title: string, } | { "kind": "line_overflow", page: number, overflow_mm: number, clipped: boolean, side: OverflowSide, snippet: string, } | { "kind": "text_outside_trim", sample: string, signatures: Array<number>, } | { "kind": "chapter_folio_overlap", sample: string, signatures: Array<number>, } | { "kind": "added_page_text_overflow", added_page_id: string, page_kind: AddedPageKind, sample: string, signatures: Array<number>, } | { "kind": "line_overflow_summary", additional_pages: number, } | { "kind": "source_pdf_damaged", page?: number | null, missing_pages?: number | null, } | { "kind": "source_pdf_unflattened_annotations", page: number, count: number, } | { "kind": "source_pdf_form_appearance", page: number, count: number, } | { "kind": "source_pdf_unknown_filter", page: number, } | { "kind": "source_pdf_recovered_streams", page: number, count: number, } | { "kind": "source_pdf_undecodable_streams", page: number, count: number, } | { "kind": "mixed_page_sizes", min_w_mm: number, max_w_mm: number, min_h_mm: number, max_h_mm: number, } | { "kind": "dropped_content", detail: string, } | { "kind": "epub_drm_detected" } | { "kind": "archive_duplicate_entry", entry: string, } | { "kind": "epub_legacy_encoding", path: string, } | { "kind": "epub_duplicate_spine_item", idref: string, } | { "kind": "epub_missing_spine_file", path: string, } | { "kind": "epub_unknown_spine_idref", idref: string, } | { "kind": "epub_language_mismatch", opf_lang: string, xhtml_lang: string, } | { "kind": "epub_rtl_direction_conflict" } | { "kind": "epub_structure_policy_ignored" } | { "kind": "epub_structure_policy_without_toc" } | { "kind": "html_structure_policy_ignored" } | { "kind": "epub_navigation_lists_skipped" } | { "kind": "epub_title_truncated", original_len: number, max_len: number, } | { "kind": "epub_unrecognized_direction", value: string, } | { "kind": "epub_unrecognized_writing_mode", value: string, } | { "kind": "epub_malformed_data_image", path: string, } | { "kind": "import_text_hidden_by_unclosed_tag", path: string, element: string, words: number, } | { "kind": "import_remote_image_omitted", path: string, url: string, } | { "kind": "import_missing_image", path: string, image_path: string, } | { "kind": "markdown_local_image_omitted", path: string, } | { "kind": "markdown_links_stripped", count: number, } | { "kind": "markdown_nested_lists_flattened", count: number, } | { "kind": "markdown_code_blocks_flattened", count: number, } | { "kind": "import_preformatted_blocks_flattened", count: number, } | { "kind": "import_inline_images_moved", count: number, } | { "kind": "import_notes_inferred", count: number, } | { "kind": "import_emptied_notes_removed", count: number, } | { "kind": "import_rich_notes_kept", count: number, } | { "kind": "markdown_strikethrough_flattened", count: number, } | { "kind": "markdown_unresolved_footnote", label: string, } | { "kind": "markdown_malformed_frontmatter" } | { "kind": "markdown_complex_table_truncated", original_columns: number, max_columns: number, } | { "kind": "docx_unresolved_note", endnote: boolean, id?: string | null, } | { "kind": "docx_track_changes_resolved", insertions: number, deletions: number, } | { "kind": "docx_comments_omitted", count: number, } | { "kind": "docx_headers_footers_omitted", count: number, } | { "kind": "docx_fields_omitted", count: number, } | { "kind": "docx_fields_flattened", count: number, } | { "kind": "docx_links_stripped", count: number, } | { "kind": "docx_hidden_text_omitted", count: number, } | { "kind": "docx_drop_caps_flattened", count: number, } | { "kind": "docx_bidi_overrides_flattened", count: number, } | { "kind": "docx_text_casing_flattened", count: number, } | { "kind": "docx_symbols_omitted", count: number, } | { "kind": "docx_text_boxes_dropped", count: number, } | { "kind": "docx_shapes_omitted", count: number, } | { "kind": "docx_equations_flattened", count: number, } | { "kind": "docx_floating_images_inlined", count: number, } | { "kind": "docx_unsupported_media", formats: string, count: number, } | { "kind": "docx_complex_tables_simplified", count: number, } | { "kind": "docx_nested_lists_flattened", count: number, } | { "kind": "docx_strikethrough_flattened", count: number, } | { "kind": "docx_macros_ignored" } | { "kind": "docx_export_svg_compatibility", count: number, } | { "kind": "docx_export_page_number_parity", first: number, } | { "kind": "export_hidden_images_omitted", count: number, } | { "kind": "export_webp_transcoded_to_png", count: number, } | { "kind": "export_markdown_containers_flattened", count: number, } | { "kind": "export_markdown_images_omitted", count: number, } | { "kind": "export_markdown_preformatted_flattened", count: number, } | { "kind": "export_markdown_alignment_dropped", count: number, } | { "kind": "export_markdown_list_numbering_dropped", count: number, } | { "kind": "export_markdown_table_header_added", count: number, } | { "kind": "export_image_omitted", asset_id: string, } | { "kind": "typst_bundle_font_skipped", family: string, reason: TypstFontSkipReason, } | { "kind": "preset_asset_not_loaded", asset_id: string, role: string, } | { "kind": "preset_asset_hash_mismatch", asset_id: string, role: string, } | { "kind": "preset_asset_shadowed_by_book", asset_id: string, role: string, } | { "kind": "preset_font_not_loaded", font_family: string, } | { "kind": "preset_newer_version", schema_version: number, supported_version: number, } | { "kind": "preset_pdf_typography_skipped" } | { "kind": "preset_warnings_omitted", count: number, } | { "kind": "combine_language_mismatch", primary_lang: string, other_lang: string, } | { "kind": "combine_direction_mismatch" } | { "kind": "undo_budget_exceeded" } | { "kind": "archive_newer_version", found: string, supported: string, } | { "kind": "edit_fallback_plain" } | { "kind": "edit_lost_ruby", count: number, } | { "kind": "edit_lost_footnotes", count: number, } | { "kind": "edit_lost_formatting", count: number, } | { "kind": "edit_caption_masked", asset_id: string, } | { "kind": "edit_caption_hidden", asset_id: string, } | { "kind": "import_no_headings_single_chapter", format: SourceFormat, } | { "kind": "import_structure_summary", format: SourceFormat, split_rule: ImportSplitRule, part_count: number, chapter_count: number, } | { "kind": "import_untitled_headings", untitled_chapters: number, untitled_parts: number, } | { "kind": "import_title_paragraph_removed", title: string, } | { "kind": "import_policy_levels_missing", format: SourceFormat, policy: StructurePolicy, present_levels: Array<number>, } | { "kind": "epub_remote_spine_item_omitted", idref: string, url: string, } | { "kind": "epub_complex_css_budget_reached", path: string, } | { "kind": "epub_css_rule_limit_reached", path: string, } | { "kind": "epub_warnings_omitted", count: number, } | { "kind": "book_rtl_direction_mismatch", lang: string, volume_id: number, text_rtl?: boolean | null, page_rtl?: boolean | null, } | { "kind": "book_rtl_text_direction_mismatch", lang: string, } | { "kind": "body_script_direction_mismatch", rtl_text: boolean, rtl_letters: number, ltr_letters: number, } | { "kind": "text_page_direction_mismatch", rtl_text: boolean, } | { "kind": "book_cjk_default_ltr", lang: string, } | { "kind": "plate_caption_long", asset_id: string, } | { "kind": "unreadable_image", asset_id: string, chapter_title: string, } | { "kind": "svg_ignores_raster_settings", asset_id: string, } | { "kind": "unassigned_chapters", count: number, } | { "kind": "nudge_same_page_skipped", before_count: number, after_count: number, } | { "kind": "fallback_fonts_not_embedded" } | { "kind": "system_font_not_embedded", family: string, reason: SystemFontSkipReason, } | { "kind": "split_container_exceeded", container_title: string, estimated_pages: number, target_pages: number, volume_count: number, } | { "kind": "split_volume_overshoot", volume_id: number, estimated_pages: number, target_pages: number, } | { "kind": "split_added_pages_changed", removed: number, added: number, } | { "kind": "book_print_selection_reset", volume_id: number, page_range: boolean, custom_signatures: boolean, } | { "kind": "page_number_start_reset", volume_id: number, chapter_title: string, } | { "kind": "page_number_anchor_removed", volume_id: number, chapter_title: string, } | { "kind": "split_compile_limit_exceeded", volume_id: number, estimated_pages: number, words: number, max_pages: number, max_words: number, };

export type SourceBlock = { node_id: NodeId, block_index: number, };

export type StructuredWarning = { code: WarningCode, message: string, detail?: WarningDetail | null, source_file?: string | null, 
/**
 * Whether the warning only records a decision, with nothing to fix. Derived from the kind
 * of `detail`: set by every constructor and recomputed when a warning is read back, so a
 * stored value never decides it.
 */
informational: boolean, page?: number | null, source_block?: SourceBlock | null, };

export type ExportManuscriptFormat = "epub" | "docx" | "markdown" | "typst_bundle";

export type ExportScope = "work" | "volume";

export type ExportManuscriptArgs = { 
/**
 * Target export format (`epub`, `docx`, `markdown`, or `typst_bundle`).
 */
format: ExportManuscriptFormat, 
/**
 * Export scope (`work` or `volume`; `typst_bundle` always targets one physical volume).
 */
scope: ExportScope, 
/**
 * Optional 1-based physical volume ID (used when `scope == "volume"` or `format == "typst_bundle"`; defaults to the first volume).
 */
volume_id?: number | null, 
/**
 * Include chapters excluded from physical volumes when `scope == "work"` (default: `false`).
 */
include_excluded: boolean, 
/**
 * Bundle Markdown illustrations into a `.zip` (`manuscript.md` + `images/*`) when images exist (default: `true`).
 */
bundle_images: boolean, 
/**
 * Bundle referenced OS system fonts whose OpenType `OS/2.fsType` permits editable redistribution into Typst `.zip` exports (default: `true`).
 */
include_system_fonts: boolean, 
/**
 * Include illustrations marked `ImagePlacement::Hidden` in manuscript exports (default: `false`).
 */
include_hidden_images: boolean, 
/**
 * Lay a `.docx` out as the printed book: title, contents, added, divider and end pages, running heads, page numbers and chapter openings. Those extra pages are left out again on import (default: `false`).
 */
include_book_layout: boolean, 
/**
 * Optional RFC 3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for package metadata; omitted uses a deterministic core timestamp.
 */
modified_utc?: string | null, };

export type ManuscriptExportReport = { format: ExportManuscriptFormat, filename_ext: string, mime_type: string, bytes: number, hidden_images_omitted: number, warnings: Array<string>, structured_warnings: Array<StructuredWarning>, };

export type PresetAssetRef = { asset_id: AssetId, 
/**
 * Lowercase 64-char hex SHA-256 of the referenced custom asset bytes so a same-named asset
 * on another machine never binds wrong artwork.
 */
sha256: string, };

export type PresetDirectionSpec = { text_direction: TextDirection, page_direction: PageDirection, };

export type PresetTocConfig = { enabled: boolean, title: string, style: TocStyle, depth: number, };

export type PresetAccentTargets = { headings: boolean, drop_cap: boolean, rules: boolean, running_head: boolean, };

export type PresetPageArtworkFraming = { fit: PageArtworkFit, rotation: ImageRotation, zoom: number, offset_x: number, offset_y: number, };

export type PresetPageOrnament = { asset?: PresetAssetRef | null, position: ChapterHeadingOrnamentPosition, height_mm: number, opacity: number, gap_mm: number, show_rule: boolean, };

export type PresetPageNumberStart = { "mode": "first_page" } | { "mode": "first_chapter" };

export type PresetDropCapSpec = { "mode": "none" } | { "mode": "typographic", font_family?: string | null, lines: number, gap_mm: number, } | { "mode": "woodcut_images", assets_by_letter: Record<string, PresetAssetRef>, lines: number, gap_mm: number, };

export type PresetLayoutSpec = { trim_width_mm: number, trim_height_mm: number, margin_inner_mm: number, margin_outer_mm: number, margin_top_mm: number, margin_bottom_mm: number, 
/**
 * `fit_sheet` fits the page to the preset's sheet and fold, keeping these margins'
 * proportions to this trim.
 */
page_size: PageSizeMode, font_family: string, font_size_pt: number, leading_pt: number, indent_em: number, chapter_start: ChapterStart, chapter_break_space_mm: number, chapter_top_space_mm: number, chapter_heading_style: ChapterHeadingStyle, chapter_heading_font?: string | null, monospace_font?: string | null, chapter_title_size_pt: number, chapter_title_case: TextCase, chapter_title_tracking_em: number, accent_color?: string | null, accent_targets: PresetAccentTargets, chapter_label_mode: ChapterLabelMode, chapter_label_text?: string | null, opening_lead_in: OpeningLeadIn, opening_lead_in_words: number, opening_lead_in_style: OpeningLeadInStyle, chapter_ornament_gap_mm: number, chapter_after_space_mm: number, chapter_heading_ornament_asset?: PresetAssetRef | null, chapter_heading_ornament_position: ChapterHeadingOrnamentPosition, chapter_heading_ornament_height_mm: number, chapter_heading_ornament_opacity: number, title_page_ornament: PresetPageOrnament, divider_ornament: PresetPageOrnament, end_page_ornament: PresetPageOrnament, include_title_page: boolean, include_end_page: boolean, justify: boolean, hyphenate: boolean, widow_orphan_control: boolean, running_headers: boolean, page_number_position: PageNumberPosition, page_number_size_pt: number, page_number_start: PresetPageNumberStart, running_head_size_pt: number, running_head_case: TextCase, running_head_italic: boolean, running_head_tracking_em: number, running_head_recto: RunningHeadRecto, scene_break_glyph: string, scene_break_asset?: PresetAssetRef | null, scene_break_height_mm: number, drop_cap: PresetDropCapSpec, title_page_framing?: PresetPageArtworkFraming | null, end_page_framing?: PresetPageArtworkFraming | null, };

export type PresetImpositionSpec = { sheet_width_mm: number, sheet_height_mm: number, format: ImpositionFormat, sheets_per_signature: number, balance_signatures: boolean, uniform_signatures: boolean, flip_edge: FlipEdge, duplex_mode: DuplexMode, reverse_manual_backs: boolean, creep_mm: number, creep_mode: CreepMode, 
/**
 * The print offsets stay in the file for older readers. Applying a preset never uses them.
 */
back_offset_x_mm: number, back_offset_y_mm: number, print_offset_x_mm: number, print_offset_y_mm: number, sheet_margin_mm: number, scaling_mode: ScalingMode, page_positioning: PagePositioning, fold_marks: boolean, trim_marks: boolean, collation_marks: boolean, spine_bounds_marks: boolean, mark_tone: MarkTone, mark_line_style: MarkLineStyle, sewing_marks: SewingMarksSpec, blank_placement: BlankPlacement, front_flyleaves: number, back_flyleaves: number, };

export type CraftPreset = { schema_version: number, quire_version: string, name: string, description?: string | null, layout: PresetLayoutSpec, toc: PresetTocConfig, imposition: PresetImpositionSpec, paper_caliper_mm: number, direction?: PresetDirectionSpec | null, };

export type ExportPresetArgs = { 
/**
 * Optional 1-based physical volume ID (defaults to the first physical volume).
 */
volume_id?: number | null, 
/**
 * Display name stored inside the preset JSON (defaults to the volume title).
 */
name?: string | null, 
/**
 * Optional short description stored inside the preset JSON.
 */
description?: string | null, 
/**
 * Opt-in: include `text_direction` and `page_direction` in `preset.direction` (default: `false`).
 */
include_direction?: boolean, };

export type InspectPresetArgs = { preset_json: string, };

export type PresetInspection = { preset: CraftPreset, 
/**
 * Settings each book of the open project would keep, for the books that keep any.
 */
kept: Array<PresetKeptSettings>, structured_warnings: Array<StructuredWarning>, };

export type PresetKeptSettings = { volume_id: number, 
/**
 * Sheets in each signature, which print instead of the preset's `sheets_per_signature`.
 */
custom_signatures?: Array<number> | null, page_range?: string | null, 
/**
 * Turn of the source pages, for PDF projects only.
 */
source_rotation?: SourceRotation | null, 
/**
 * Whether Title, End, divider or added-page artwork keeps a framing the preset does not replace.
 */
artwork_framing: boolean, 
/**
 * Whether the book keeps its own printer check and print offsets. A preset never applies them.
 */
printer_calibration: boolean, };

export type ApplyPresetArgs = { 
/**
 * Raw `.quire-preset.json` text (max `256 KiB`).
 */
preset_json: string, 
/**
 * Optional 1-based target physical volume ID (`None` applies to all volumes in one undo step).
 */
volume_id?: number | null, 
/**
 * Opt-in: apply `preset.direction` when present in the preset (default: `false`).
 */
apply_direction?: boolean, };

export type PresetExported = { name: string, preset_json: string, bytes: number, warnings: Array<string>, structured_warnings: Array<StructuredWarning>, };

export type PresetApplied = { preset_name: string, 
/**
 * Volumes whose settings changed. Empty when the preset already matched, in which case the
 * apply leaves history and `state_version` untouched.
 */
volumes_updated: Array<number>, 
/**
 * Settings the target books kept, for the books that keep any.
 */
kept: Array<PresetKeptSettings>, direction_applied: boolean, pdf_imposition_only: boolean, state_version: number, warnings: Array<string>, structured_warnings: Array<StructuredWarning>, };

export type ReplaceImageConflictPolicy = "preserve_quire_replaced" | "overwrite_with_incoming";

export type ChromeAssetPolicy = "promote_to_custom" | "clear_unmatched";

export type ReplaceMatchDecision = "drop" | "keep";

export type ReplaceMatchReviewKind = "chapter_override" | "figure_caption_override";

export type ReplaceMatchEvidence = "positional_only" | "ambiguous_candidate" | "title_only";

export type ReplaceMatchReviewRow = { row_id: string, kind: ReplaceMatchReviewKind, old_label: string, candidate_new_label: string, old_context?: string | null, candidate_new_context?: string | null, evidence: ReplaceMatchEvidence, decision: ReplaceMatchDecision, };

export type ReplaceManuscriptStageOptions = { 
/**
 * Keep per-chapter `leading_delta_pt` and `tracking_em` nudges on matched chapters
 * (default `false`: reset nudges because edited prose changes line wraps).
 */
preserve_nudges: boolean, 
/**
 * Conflict policy for book illustrations previously replaced in Quire.
 */
image_conflict_policy: ReplaceImageConflictPolicy, 
/**
 * Handling for layout chrome slots referencing unmatched old book assets.
 */
chrome_asset_policy: ChromeAssetPolicy, 
/**
 * Optional explicit heading-splitting policy applied while parsing the incoming manuscript.
 */
structure_policy: StructurePolicy, 
/**
 * Per-row review decisions keyed by `ReplaceMatchReviewRow.row_id`.
 */
match_overrides?: Record<string, ReplaceMatchDecision>, };

export type ApplyReplaceManuscriptArgs = { stage_id: string, expected_state_version: number, source_digest: string, };

export type SplitsMigrationStatus = "preserved" | "reset_to_single_volume";

export type ReplaceImageConflict = { asset_id: AssetId, incoming_asset_id: AssetId, resolution: ReplaceImageConflictPolicy, };

export type ChromeAssetAction = "preserved" | "promoted_to_custom" | "cleared";

export type ChromeAssetMigrationItem = { original_asset_id: AssetId, target_asset_id?: AssetId | null, action: ChromeAssetAction, };

export type ReplaceManuscriptStageReport = { stage_id: string, state_version: number, source_digest: string, options: ReplaceManuscriptStageOptions, before_chapters: number, after_chapters: number, matched_chapters: number, matched_by_position_fallback: number, added_chapters: Array<string>, added_chapters_omitted: number, removed_chapters: Array<string>, removed_chapters_omitted: number, splits_status: SplitsMigrationStatus, replaced_image_conflicts: Array<ReplaceImageConflict>, replaced_image_conflicts_omitted: number, lost_containers: Array<string>, lost_containers_omitted: number, lost_user_renames_or_exclusions: Array<string>, lost_user_renames_or_exclusions_omitted: number, chrome_assets: Array<ChromeAssetMigrationItem>, chrome_assets_omitted: number, images_preserved_overrides: number, images_dropped_overrides: number, chapter_overrides_migrated: number, chapter_overrides_dropped: number, divider_overrides_migrated: number, divider_overrides_dropped: number, added_pages_preserved: number, added_pages_dropped: Array<string>, added_pages_dropped_omitted: number, keep_with_next_cleared: number, 
/**
 * Chapters left out of print that the incoming file does not carry. They stay in the book,
 * still left out, with no question asked.
 */
excluded_chapters_kept: number, review_rows: Array<ReplaceMatchReviewRow>, review_rows_omitted: number, undo_available: boolean, undo_warning?: StructuredWarning | null, import_warnings: Array<string>, structured_import_warnings: Array<StructuredWarning>, };

export type ErrorCode = "no_project" | "volume_not_found" | "node_not_found" | "asset_not_found" | "asset_exists" | "empty_volume" | "volume_too_large" | "nothing_to_undo" | "nothing_to_redo" | "unsupported_for_pdf" | "invalid_input" | "plain_newline_unsupported" | "project_archive_full" | "stale_preview" | "import_failed" | "pdf_import_failed" | "typeset_failed" | "impose_failed" | "archive_failed";

export type OversizeErrorDetails = { volume_id: number, words: number, estimated_pages: number, max_words: number, max_pages: number, table_cells?: number, max_table_cells?: number, };

export type MarkupErrorDetail = { "kind": "unsupported_alias", tag: string, canonical: string, } | { "kind": "unsupported_tag", tag: string, } | { "kind": "tag_attributes", tag: string, } | { "kind": "mismatched_close", found: string, expected: string, } | { "kind": "closing_br" } | { "kind": "unexpected_close", tag: string, } | { "kind": "self_closing", tag: string, } | { "kind": "unclosed_tag", tag: string, expected: string, } | { "kind": "nested_footnote" } | { "kind": "empty_tag", tag: string, } | { "kind": "nested_in_plain_tag", tag: string, } | { "kind": "rt_outside_ruby" } | { "kind": "ruby_format" } | { "kind": "unescaped_lt" } | { "kind": "malformed_close", tag: string, } | { "kind": "invalid_entity", entity: string, } | { "kind": "nesting_too_deep", max: number, } | { "kind": "too_large" } | { "kind": "nul_byte" };

export type ErrorReason = "empty_file" | "quire_as_source" | "docm_unsupported" | "doc_legacy_unsupported" | "odt_unsupported" | "docx_not_enabled" | "docx_is_epub" | "invalid_docx" | "invalid_text_encoding" | "html_tag_soup" | "unsupported_format" | "not_zip" | "drm" | "content_limit" | "import_size_limit" | "missing_package" | "no_content" | "malformed_markup" | "corrupt_container" | "combine_too_many_files" | "combine_too_large" | "combine_pdf_or_quire" | "append_pdf_or_quire" | "replace_pdf_or_quire" | "replacement_expired" | "missing_book_title" | "pdf_invalid" | "pdf_encrypted" | "pdf_empty" | "pdf_too_large" | "pdf_page_tree_limit" | "pdf_page_content_limit" | "missing_manifest" | "unsupported_version" | "missing_asset" | "archive_size_limit" | "unsafe_path" | "bad_manifest" | "corrupt_zip" | "invalid_structure" | "invalid_settings" | "invalid_page_range" | "too_many_selected_pages" | "empty_page_range" | "no_fonts" | "invalid_impose_option" | "image_too_large" | "image_pixel_limit" | "page_hidden" | "would_empty_book" | "text_outside_trim" | "invalid_image" | "no_illustrations" | "signature_index_min" | "invalid_color" | "invalid_inline_markup" | "invalid_pattern" | "pattern_too_complex" | "split_not_chapter" | "split_block_out_of_range" | "split_not_boundary" | "split_title_too_long" | "split_empty_chapter" | "split_at_chapter_start" | "split_point_repeated" | "invalid_paragraph_split" | "invalid_paragraph_join" | "invalid_figure_move" | "docx_relationship_limit";

export type FontAdmissionErrorCode = "invalid_filename" | "zip_rejected" | "invalid_container" | "too_many_collection_faces" | "duplicate_face_offset" | "duplicate_table_tag" | "table_out_of_bounds" | "invalid_cmap" | "invalid_table_header" | "invalid_loca" | "invalid_cpal" | "invalid_colr" | "unclipped_colr_fill" | "colr_budget_exceeded" | "colr_cycle_or_depth" | "invalid_palette_index" | "open_type_parse_failed" | "empty_family_name" | "shaping_or_subsetting_failed" | "internal_parser_panic";

export type RangeUnit = "mm" | "pt" | "em" | "percent" | "characters" | "pages" | "lines" | "stations";

export type RangeViolation = { field: string, min: number, max: number, unit?: RangeUnit, got?: number, };

export type StructuredError = { code: ErrorCode, message: string, causes?: Array<string>, oversize?: OversizeErrorDetails, reason?: ErrorReason, range?: RangeViolation, 
/**
 * The cap `reason` (or `project_archive_full`) refers to.
 */
limit?: number, volume_id?: number, page?: number, markup?: MarkupErrorDetail, room?: RoomShortfall, };

export type RoomShortfall = { "kind": "margins", fields: Array<string>, axis: MarginAxis, margins_mm: [number, number], trim_mm: number, 
/**
 * The smallest page these margins allow: their sum plus the text block floor.
 */
min_trim_mm: number, 
/**
 * Margins that fit this page, carried from the page they were set on.
 */
fit_margins_mm: [number, number], } | { "kind": "sheet_margin", fields: Array<string>, value_mm: number, 
/**
 * The largest sheet margin this sheet and fold allow, in tenths of a millimetre.
 */
max_mm: number, sheet_width_mm: number, sheet_height_mm: number, } | { "kind": "fit_page", fields: Array<string>, room_width_mm: number, room_height_mm: number, floor_mm: number, format: ImpositionFormat, sheet_width_mm: number, sheet_height_mm: number, };

export type MarginAxis = "horizontal" | "vertical";

export type BookDiagnostics = { total_pages: number, blank_verso_pages: Array<number>, 
/**
 * Pages whose artwork reaches past the text block, as a full-bleed plate does. Their ink can
 * print up to the trim.
 */
edge_art_pages?: Array<number>, estimated_spine_mm: number, chapters: Array<ChapterMetrics>, 
/**
 * Auto-generated / customizable book chrome pages (Title page, Book/Part dividers, End page).
 */
special_pages?: Array<SpecialPageMarker>, 
/**
 * The first page that prints a page number, and where the number prints.
 */
first_folio?: FolioMark | null, 
/**
 * Multi-page chapters whose final page has 1..=4 trailing lines.
 */
short_trailing_pages: Array<ShortTrailingPage>, 
/**
 * Genuine single-line widows and orphans verified across page boundaries.
 */
widows_and_orphans: Array<WidowOrphanIssue>, 
/**
 * Illustrations and layout artwork with low or critical effective print DPI (< 200 DPI).
 */
image_warnings: Array<ImageDiagnostic>, 
/**
 * Printed pages of chapter figures, keyed by ImageSpec occurrence rather than shared asset.
 */
image_pages?: { [key in string]: number }, signature_plan: SignaturePlan, 
/**
 * If present, the final signature of `signature_plan` carries only 1..=4 placed pages.
 */
signature_overflow_pages?: number | null, 
/**
 * Actionable layout, font, overflow, and binding-thickness warnings surfaced during compilation.
 */
warnings: Array<string>, 
/**
 * Machine-readable counterpart to `warnings` with stable `WarningCode` tags.
 */
structured_warnings?: Array<StructuredWarning>, };

export type MemoryProfile = "low_memory" | "balanced" | "fast";

export type PreviewFormat = "svg" | "pdf";

export type PreviewPageKind = "title_page" | "divider_page" | "added_page" | "end_page";

export type ChapterPreview = { node_id: NodeId, title: string, format: PreviewFormat, 
/**
 * Zero-based starting page offset of this preview window within the chapter.
 */
page_offset: number, total_chapter_pages: number, 
/**
 * `true` when the chapter exceeded the preview budget, so `total_chapter_pages` is the
 * core's page estimate (`structure::estimate_node_raw_pages`) instead of a typeset count.
 */
total_pages_estimated: boolean, rendered_pages: number, 
/**
 * `true` when the chapter has more pages past this window or was truncated to fit preview budgets.
 */
truncated: boolean, svgs?: Array<string>, 
/**
 * Figure occurrences in the typeset slice, in one-based chapter preview coordinates.
 */
image_pages?: { [key in string]: number }, warnings: Array<string>, 
/**
 * Machine-readable counterpart to `warnings` with stable `WarningCode` tags.
 */
structured_warnings?: Array<StructuredWarning>, };

export type ActiveFontRef = { 
/**
 * Lowercase hex SHA-256 digest of the font file bytes.
 */
digest: string, 
/**
 * Display filename, archive entry name, or OS font filename shown to the user if quarantined.
 */
name: string, 
/**
 * `true` when this font was discovered from the host OS rather than uploaded or archived.
 */
is_system_font: boolean, };

export type QuarantinedFontEntry = { 
/**
 * Lowercase hex SHA-256 digest of the font file bytes.
 */
digest: string, 
/**
 * Display filename or archive entry name shown in the Studio notice and font library.
 */
name: string, 
/**
 * `true` when this font belongs to the host OS font directory (cannot be deleted by Quire).
 */
is_system_font: boolean, };

export type FontDecision = "Removed" | "Purged" | "Reenabled";

export type FontQuarantineState = { 
/**
 * Legacy unowned in-flight list (promoted unconditionally on startup for backwards compatibility).
 */
in_flight?: Array<ActiveFontRef>, 
/**
 * Owner-keyed in-flight compile sentinels (`pid-...` on Native, `tab-...` in Browser Mode).
 * Only owners confirmed no longer alive are promoted on startup so live concurrent tabs or
 * sibling CLI/server processes never quarantine each other's healthy fonts.
 */
in_flight_by_owner?: { [key in string]: Array<ActiveFontRef> }, 
/**
 * Fonts skipped automatically on subsequent loads until the user re-enables or removes them.
 */
quarantined?: Array<QuarantinedFontEntry>, 
/**
 * Canonical digest set of the most recent browser `wasm_oom` failure so a repeated OOM on
 * the exact same active non-bundled fonts is attributed and quarantined, while a one-off
 * giant-book OOM does not turn off healthy fonts.
 */
last_oom_key?: string | null, 
/**
 * Hosts without a separate asset history keep the latest decision per digest here.
 */
decisions?: { [key in string]: [number, FontDecision] }, 
/**
 * Changes only on a decision or a new quarantine, never on ordinary compile activity.
 */
policy_revision?: number | null, 
/**
 * Readers older than this revision may have missed a purge.
 */
purge_floor?: number | null, };

export type FontRemovalTargets = { names: Array<string>, digests: Array<string>, };

export type InspectStructureArgs = { tree_offset: number, tree_limit: number, };

export type GetVolumeSettingsArgs = { volume_id: number, };

export type SplitPoint = { node_id: NodeId, block_index: number, 
/**
 * `false`: the block becomes the new chapter's title (a heading or short paragraph) or is
 * dropped (a scene break, giving an untitled chapter). `true`: the block stays as the first
 * block of an untitled chapter that starts there.
 */
keep_block?: boolean, };

export type SplitAtArgs = { 
/**
 * Blocks that open chapters, at most 5,000.
 */
points: Array<SplitPoint>, 
/**
 * Required with more than one point: the `state_version` the points were chosen at.
 */
expected_state_version?: number, 
/**
 * Report the chapters the split would leave without changing anything.
 */
dry_run?: boolean, };

export type OrganizeLiteraryCommand = { "group": { kind: NodeKind, title: string, member_ids: Array<NodeId>, } } | { "ungroup": { node_id: NodeId, } } | { "update": { node_id: NodeId, title?: string, kind?: NodeKind, excluded?: boolean, } } | { "merge_with_previous": { node_id: NodeId, } } | { "split_at": SplitAtArgs };

export type FormatBreakSignal = "centered" | "bold" | "scene_breaks";

export type ChapterBreakRule = { "headings": { levels?: Array<number>, } } | "chapter_label" | "numeral" | { "starts_with": { prefix: string, case_sensitive?: boolean, } } | { "format": { signal: FormatBreakSignal, } } | { "regex": { pattern: string, case_sensitive?: boolean, } };

export type FindChapterBreaksArgs = { 
/**
 * Chapters to scan; a part or other group scans its chapters. Omitted scans the whole book.
 */
scope_node_ids?: Array<NodeId>, rule: ChapterBreakRule, 
/**
 * Longest block text, in characters, that text and format rules read (default 120, at
 * most 500). Headings rules read every heading.
 */
max_chars?: number, 
/**
 * Whether text and format rules also read headings (default true).
 */
include_headings?: boolean, };

export type PhysicalSplitsCommand = { "explicit": { splits: Array<PhysicalSplitSpec>, subtitle_pattern?: string, dry_run: boolean, expected_state_version?: number, } } | { "auto": { node_ids?: Array<NodeId>, target_pages: number, title_prefix?: string, subtitle_pattern?: string, respect_containers: boolean, dry_run: boolean, expected_state_version?: number, } };

export type ReadChapterArgs = { node_id: NodeId, offset: number, limit: number, 
/**
 * Block text format: `plain` (default) or `markup` (populates lossless canonical `markup` alongside plain `text`).
 */
format?: TextFormat, 
/**
 * Include structured `inlines` (and nested blockquote/list/table inline data) for visual rendering (default: `false`).
 */
include_inlines?: boolean, include_neighbors?: boolean, };

export type SetNodesExcludedArgs = { node_ids: Array<NodeId>, excluded: boolean, expected_state_version?: number, };

export type ReplaceOptions = { case_sensitive: boolean, include_titles: boolean, 
/**
 * Match only where the find text is not glued to a letter or digit on a word edge.
 */
whole_word?: boolean, 
/**
 * Read the find text as a regular expression, and `$1`, `$name` and `$$` in the replacement
 * as its groups and a dollar sign.
 */
regex?: boolean, samples?: SampleWindow, 
/**
 * Match each placement of a shared image caption independently.
 */
caption_placements?: boolean, 
/**
 * Read the title and blocks of the nodes in scope and nothing below them. A container without
 * blocks of its own otherwise stands for everything below it.
 */
own_only?: boolean, 
/**
 * Specific change occurrences to exclude from this run.
 */
skip?: Array<ChangeOccurrence>, 
/**
 * Apply ONLY these specific change occurrences (mutually exclusive with `skip`).
 */
only?: Array<ChangeOccurrence>, };

export type SmartTypographyOptions = { 
/**
 * Rules to run; `None` runs every rule.
 */
rules?: Array<SmartRule>, samples?: SampleWindow, 
/**
 * Match each placement of a shared image caption independently.
 */
caption_placements?: boolean, 
/**
 * Read the title and blocks of the nodes in scope and nothing below them. A container without
 * blocks of its own otherwise stands for everything below it.
 */
own_only?: boolean, 
/**
 * Specific change occurrences to exclude from this run.
 */
skip?: Array<ChangeOccurrence>, 
/**
 * Apply ONLY these specific change occurrences (mutually exclusive with `skip`).
 */
only?: Array<ChangeOccurrence>, };

export type BlockRepairResult = { block_index: number, state_version: number, };

export type MoveDirection = "up" | "down";

export type SplitParagraphArgs = { node_id: NodeId, block_index: number, char_offset: number, expected_state_version?: number, };

export type JoinParagraphArgs = { node_id: NodeId, block_index: number, expected_state_version?: number, };

export type MoveFigureArgs = { node_id: NodeId, block_index: number, direction: MoveDirection, expected_state_version?: number, };

export type ReplaceTextArgs = { scope_node_ids?: Array<NodeId>, find: string, 
/**
 * Left out, this is a search: the report lists every match, and `dry_run` must be set.
 */
replace?: string, options: ReplaceOptions, dry_run: boolean, expected_state_version?: number, };

export type SmartTypographyArgs = { scope_node_ids?: Array<NodeId>, options: SmartTypographyOptions, dry_run: boolean, expected_state_version?: number, };

export type EditTextCommand = { "edit_block": { node_id: NodeId, block_index: number, new_text?: string, format?: TextFormat, align?: BlockAlignPatch, expected_state_version?: number, } } | { "delete_blocks": { node_id: NodeId, block_indices: Array<number>, expected_state_version?: number, } } | { "replace": ReplaceTextArgs } | { "smart_typography": SmartTypographyArgs };

export type DictionaryInfo = { id: string, name: string, language?: string | null, encoding: string, aff_bytes: number, dic_bytes: number, sha256: string, source?: string | null, license?: string | null, };

export type WordReviewCategory = "artifact" | "unknown_word";

export type WordReviewReason = "mixed_digit" | "broken_hyphen" | "source_marker" | "unknown_word";

export type SegmentScanOptions = { include_artifacts: boolean, include_source_markers: boolean, include_unknown_words: boolean, };

export type WordReviewOptions = { scope_node_ids?: Array<NodeId>, include_artifacts?: boolean, include_source_markers?: boolean, include_unknown_words?: boolean, offset?: number, limit?: number, filter?: string, defer_group_details?: boolean, };

export type WordReviewSample = { node_id: NodeId, chapter_title: string, block_index?: number | null, before: string, matched: string, after: string, };

export type WordReviewGroup = { key: string, word: string, category: WordReviewCategory, reason: WordReviewReason, count: number, suggestions: Array<string>, sample: WordReviewSample, whole_word_replaceable: boolean, acceptable: boolean, };

export type WordReviewReport = { state_version: number, book_language?: string | null, dictionary_id?: string | null, dictionary_name?: string | null, dictionary_language?: string | null, total_words_scanned: number, total_groups: number, total_occurrences: number, artifact_groups: number, unknown_groups: number, accepted_count: number, skipped_code_blocks: number, groups: Array<WordReviewGroup>, offset: number, limit: number, has_more: boolean, };

export type WordOccurrenceItem = { node_id: NodeId, chapter_title: string, block_index?: number | null, change_ordinal?: number | null, inspect_ordinal?: number | null, before: string, matched: string, after: string, };

export type WordOccurrencesReport = { state_version: number, key: string, word: string, reason: WordReviewReason, suggestions: Array<string>, whole_word_replaceable: boolean, replacement_skip?: Array<ChangeOccurrence>, has_shared_caption: boolean, acceptable: boolean, total: number, offset: number, limit: number, has_more: boolean, items: Array<WordOccurrenceItem>, };

export type ListWordOccurrencesArgs = { scope_node_ids?: Array<NodeId>, key: string, reason: WordReviewReason, include_artifacts?: boolean, include_source_markers?: boolean, include_unknown_words?: boolean, offset?: number, limit?: number, };

export type AcceptWordsArgs = { words: Array<string>, expected_state_version?: number, };

export type AcceptedWordsReport = { state_version: number, words: Array<string>, total: number, };

export type InspectImagesArgs = { volume_id: number, };

export type ConfigureImageArgs = { asset_id: AssetId, spec: ImageSpecPatch, };

export type SetImageDpiCapsArgs = { enabled: boolean, };

export type ImageDpiCapsReport = { eligible: number, changed: number, };

export type ApplyBookAssetBatchCommand = { batch_id: string, dry_run?: boolean, selected_asset_ids?: Array<AssetId>, expected_state_version?: number, };

export type DiscardBookAssetBatchCommand = { batch_id?: string, };

export type DiscardReplaceManuscriptArgs = { 
/**
 * Discards only when the staged plan has this ID, so a late cancel keeps a newer stage.
 */
stage_id?: string, };

export type SetTypographyArgs = { volume_id: number, patch: TypographyPatch, 
/**
 * Preview page-count, sheet, blank, and book-pages impact without mutating state.
 */
dry_run: boolean, 
/**
 * Optional optimistic lock matching `state_version` (`StalePreview` on mismatch).
 */
expected_state_version?: number, };

export type SetImpositionArgs = { volume_id: number, patch: ImpositionPatch, };

export type ResetSettingsArgs = { volume_id: number, typography: Array<keyof TypographyPatch>, imposition: Array<keyof ImpositionPatch>, expected_state_version?: number | null, };

export type PreviewImpositionArgs = { spec: ImpositionSpec, query: ImpositionPreviewQuery, source_volume_id?: number, };

export type NudgeTrailingPagesArgs = { volume_id: number, max_leading_delta_pt: number, max_tracking_em: number, dry_run: boolean, expected_state_version?: number, };

export type PreviewChapterArgs = { volume_id: number, 
/**
 * Optional chapter `node_id` (defaults to the first chapter in the volume).
 */
node_id?: NodeId, max_pages: number, 
/**
 * Zero-based starting page offset for sliding-window browsing through longer chapters.
 */
page_offset: number, 
/**
 * Allow previewing an excluded/unassigned chapter using the volume's typography settings.
 */
allow_unassigned: boolean, format: PreviewFormat, 
/**
 * Optional named special-page selector (`title_page`, `divider_page`, `added_page`, `end_page`).
 */
page_kind?: PreviewPageKind, 
/**
 * Required when `page_kind == "added_page"`: ID of the user-added binder page to preview.
 */
added_page_id?: string, };

export type CompileBookArgs = { volume_id: number, };

export type ImposePdfArgs = { volume_id: number, 
/**
 * Optional 1-based signature number to export just that signature while keeping global page numbers and collation step.
 */
signature_index?: number, 
/**
 * Export every individual signature as separate PDFs bundled into one `.zip` archive.
 */
all_signatures_zip: boolean, };

export type SetSessionLimitsArgs = { memory_profile?: MemoryProfile, 
/**
 * Estimated page ceiling override: `null` resets to the profile default, `0` disables the
 * ceiling at the user's own risk, and a positive integer raises the cap.
 */
max_compile_pages?: number | null, };

export type SessionLimitsReport = { memory_profile: MemoryProfile, max_compile_pages: number | null, effective_max_pages: number | null, effective_max_words: number | null, };

export type GetTracesArgs = { 
/**
 * Clear the ring buffer after returning the report.
 */
clear: boolean, };

export type ListAcceptedWordsArgs = { filter?: string, };

export type CoreCommand = { "inspect_structure": InspectStructureArgs } | { "get_volume_settings": GetVolumeSettingsArgs } | { "organize_literary": OrganizeLiteraryCommand } | { "find_chapter_breaks": FindChapterBreaksArgs } | { "set_physical_splits": PhysicalSplitsCommand } | { "set_nodes_excluded": SetNodesExcludedArgs } | { "read_chapter": ReadChapterArgs } | { "split_paragraph": SplitParagraphArgs } | { "join_paragraph": JoinParagraphArgs } | { "move_figure": MoveFigureArgs } | { "edit_text": EditTextCommand } | { "review_words": WordReviewOptions } | { "list_word_occurrences": ListWordOccurrencesArgs } | { "accept_words": AcceptWordsArgs } | { "remove_accepted_words": AcceptWordsArgs } | { "list_accepted_words": ListAcceptedWordsArgs } | "undo" | "redo" | { "undo_at": number } | { "redo_at": number } | { "inspect_images": InspectImagesArgs } | { "configure_image": ConfigureImageArgs } | { "set_image_dpi_caps": SetImageDpiCapsArgs } | { "apply_book_asset_batch": ApplyBookAssetBatchCommand } | { "discard_book_asset_batch": DiscardBookAssetBatchCommand } | { "export_preset": ExportPresetArgs } | { "inspect_preset": InspectPresetArgs } | { "apply_preset": ApplyPresetArgs } | { "apply_replace_manuscript": ApplyReplaceManuscriptArgs } | { "discard_replace_manuscript": DiscardReplaceManuscriptArgs } | { "set_typography": SetTypographyArgs } | { "set_imposition": SetImpositionArgs } | { "reset_settings": ResetSettingsArgs } | { "preview_imposition": PreviewImpositionArgs } | { "nudge_trailing_pages": NudgeTrailingPagesArgs } | { "preview_chapter": PreviewChapterArgs } | { "compile_book": CompileBookArgs } | { "impose_pdf": ImposePdfArgs } | { "set_session_limits": SetSessionLimitsArgs } | { "get_traces": GetTracesArgs } | "close_project";

