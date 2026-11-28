use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::PageRanges;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontStyle};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;
use typst_svg::SvgOptions;

use crate::diagnostics::{BookDiagnostics, analyze_document, detect_line_overflows};
use crate::images::{effective_inline_box_mm, prepare_image_for_print, validate_image_bytes};
use crate::impose::ImpositionSpec;
use crate::model::{
    AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DropCapStyle, FolioPosition,
    ImagePlacement, ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId, PageDirection,
    PhysicalBook, SourceWritingMode, TextDirection, TocStyle, Work,
    is_cjk_traditionally_vertical_language, is_rtl_language, primary_lang_subtag,
};

/// Hard post-layout page cap protecting both native servers and the 4 GiB wasm32 heap
/// against pathological layout combinations that bypass pre-compile heuristics.
pub const MAX_ACTUAL_COMPILE_PAGES: usize = 2_200;
const LOW_MEMORY_MAX_ACTUAL_COMPILE_PAGES: usize = 750;
const MAX_PREVIEW_WORDS: usize = 25_000;
const MAX_PREVIEW_BLOCKS: usize = 500;

/// User-configurable memory vs. speed profile for typesetting and layout caching.
///
/// - `LowMemory`: tighter single-volume ceiling (~500 est. / 750 actual pages) and aggressive
///   cache eviction after every compile/preview so low-RAM laptops and mobile browsers avoid OOM.
/// - `Balanced` (default): standard ~1,500 est. / 2,200 actual page ceiling with full cache eviction
///   between compiles so RAM stays flat across long sessions.
/// - `Fast`: keeps recent Typst `comemo` memoization frames alive across incremental edits for
///   faster re-previews and re-compiles at higher peak memory usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryProfile {
    LowMemory,
    #[default]
    Balanced,
    Fast,
}

impl MemoryProfile {
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low_memory" | "low-memory" | "low" => Some(Self::LowMemory),
            "balanced" | "default" => Some(Self::Balanced),
            "fast" | "high_memory" | "high" => Some(Self::Fast),
            _ => None,
        }
    }

    pub fn max_compile_words(self) -> usize {
        match self {
            Self::LowMemory => 150_000,
            Self::Balanced | Self::Fast => crate::session::MAX_COMPILE_WORDS,
        }
    }

    pub fn max_compile_est_pages(self) -> usize {
        match self {
            Self::LowMemory => 500,
            Self::Balanced | Self::Fast => crate::session::MAX_COMPILE_EST_PAGES,
        }
    }

    pub fn max_actual_compile_pages(self) -> usize {
        match self {
            Self::LowMemory => LOW_MEMORY_MAX_ACTUAL_COMPILE_PAGES,
            Self::Balanced | Self::Fast => MAX_ACTUAL_COMPILE_PAGES,
        }
    }

    pub fn evict_typst_cache(self) {
        match self {
            Self::LowMemory | Self::Balanced => comemo::evict(0),
            Self::Fast => comemo::evict(10),
        }
    }
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TypesetError {
    #[error("no fonts loaded in font registry")]
    NoFonts,
    #[error("typst compile failed: {0}")]
    Compile(String),
    #[error("typst pdf export failed: {0}")]
    PdfExport(String),
    #[error(
        "compiled volume exceeds hard page ceiling ({pages} pages > {max_pages} max); split into smaller physical volumes or increase trim / reduce font size"
    )]
    PageLimitExceeded { pages: usize, max_pages: usize },
}

/// Evicts Typst's process-global `comemo` memoization cache so compiled frames do not
/// accumulate unboundedly across native HTTP sessions or exhaust wasm32's 4 GiB memory space.
pub fn evict_typst_cache() {
    comemo::evict(0);
}

/// Builds a reusable Typst standard library handle so sessions avoid
/// re-initializing the stdlib on every compile or chapter preview.
pub fn new_library() -> LazyHash<Library> {
    LazyHash::new(Library::default())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewFormat {
    #[default]
    Svg,
    Pdf,
}

/// Fast single-chapter preview rendered with the active volume's exact typography settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterPreview {
    pub node_id: NodeId,
    pub title: String,
    pub format: PreviewFormat,
    /// Zero-based starting page offset of this preview window within the chapter.
    #[serde(default)]
    pub page_offset: usize,
    pub total_chapter_pages: usize,
    pub rendered_pages: usize,
    /// `true` when the chapter has more pages past this window or was truncated to fit preview budgets.
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub svgs: Vec<String>,
    #[serde(skip)]
    pub pdf_bytes: Option<Vec<u8>>,
    pub warnings: Vec<String>,
}

/// Platform-agnostic in-memory font store (works identically on native and `wasm32`).
#[derive(Clone)]
pub struct FontRegistry {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FontRegistry {
    pub fn new() -> Self {
        Self {
            book: LazyHash::new(FontBook::new()),
            fonts: Vec::new(),
        }
    }

    /// Loads all faces from a `.ttf`, `.otf`, or `.ttc` byte buffer.
    /// Returns the number of faces registered.
    pub fn add_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        self.add_font_bytes_with_families(bytes).0
    }

    /// Loads all faces from a `.ttf`, `.otf`, or `.ttc` byte buffer and returns
    /// `(faces_added, distinct_lowercase_family_names)`.
    pub fn add_font_bytes_with_families(&mut self, bytes: Vec<u8>) -> (usize, Vec<String>) {
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut families = Vec::new();
        let mut book = (*self.book).clone();
        for font in Font::iter(data) {
            let info = font.info().clone();
            let fam_lower = info.family.to_ascii_lowercase();
            if !families.contains(&fam_lower) {
                families.push(fam_lower);
            }
            book.push(info);
            self.fonts.push(font);
            added += 1;
        }
        self.book = LazyHash::new(book);
        (added, families)
    }

    /// Appends all font faces from another registry via cheap `Arc`-backed `Font` clones
    /// (allows cached system default fonts to share memory across sessions without duplicating buffers).
    pub fn extend_from(&mut self, other: &FontRegistry) -> usize {
        if other.fonts.is_empty() {
            return 0;
        }
        let mut book = (*self.book).clone();
        for font in &other.fonts {
            book.push(font.info().clone());
            self.fonts.push(font.clone());
        }
        self.book = LazyHash::new(book);
        other.fonts.len()
    }

    pub fn face_count(&self) -> usize {
        self.fonts.len()
    }

    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .book
            .families()
            .map(|(name, _)| name.to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn has_family(&self, family: &str) -> bool {
        self.book
            .families()
            .any(|(name, _)| name.eq_ignore_ascii_case(family))
    }

    pub fn family_has_bold(&self, family: &str) -> bool {
        self.fonts.iter().any(|f| {
            f.info().family.eq_ignore_ascii_case(family)
                && f.info().variant.weight.to_number() >= 600
        })
    }

    pub fn family_has_italic(&self, family: &str) -> bool {
        self.fonts.iter().any(|f| {
            f.info().family.eq_ignore_ascii_case(family)
                && matches!(
                    f.info().variant.style,
                    FontStyle::Italic | FontStyle::Oblique
                )
        })
    }

    /// Returns `true` if at least one loaded font face contains a glyph for `ch`.
    pub fn has_glyph(&self, ch: char) -> bool {
        let cp = ch as u32;
        self.fonts.iter().any(|f| f.info().coverage.contains(cp))
    }

    /// Returns `true` if a loaded face belonging to `family` contains a glyph for `ch`.
    pub fn family_has_glyph(&self, family: &str, ch: char) -> bool {
        let cp = ch as u32;
        self.fonts
            .iter()
            .any(|f| f.info().family.eq_ignore_ascii_case(family) && f.info().coverage.contains(cp))
    }

    /// Returns `true` if a loaded face belonging to `family` broadly covers CJK Extension B (Plane 2).
    pub fn family_covers_cjk_ext_b(&self, family: &str) -> bool {
        self.fonts.iter().any(|f| {
            f.info().family.eq_ignore_ascii_case(family)
                && CJK_EXT_B_SAMPLES
                    .iter()
                    .all(|&ch| f.info().coverage.contains(ch as u32))
        })
    }

    /// Returns the first loaded font family (not already in `exclude`) covering all `samples`
    /// (or any char in `samples` when `require_all` is `false`).
    pub fn find_family_for_chars(
        &self,
        samples: &[char],
        require_all: bool,
        exclude: &[String],
    ) -> Option<String> {
        self.fonts.iter().find_map(|f| {
            let fam = &f.info().family;
            if exclude.iter().any(|e| e.eq_ignore_ascii_case(fam)) {
                return None;
            }
            let matches = if require_all {
                samples
                    .iter()
                    .all(|&ch| f.info().coverage.contains(ch as u32))
            } else {
                samples
                    .iter()
                    .any(|&ch| f.info().coverage.contains(ch as u32))
            };
            matches.then(|| fam.clone())
        })
    }
}

/// Representative code points across Unicode Plane 2 (CJK Unified Ideographs Extension B, U+20000..=U+2A6DF).
/// Both must be present so standard BMP CJK fonts with a handful of Jōyō Ext-B glyphs (e.g. U+20B9F)
/// are not mistaken for full Ext-B coverage fonts.
const CJK_EXT_B_SAMPLES: [char; 2] = ['\u{20000}', '\u{2A000}'];

fn collect_cjk_ext_b_from_str(s: &str, out: &mut Vec<char>) {
    for c in s.chars() {
        if matches!(c as u32, 0x20000..=0x2FA1F) && !out.contains(&c) {
            out.push(c);
            if out.len() >= 16 {
                return;
            }
        }
    }
}

fn collect_cjk_ext_b_from_inlines(inlines: &[Inline], out: &mut Vec<char>) {
    for inline in inlines {
        if out.len() >= 16 {
            return;
        }
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                collect_cjk_ext_b_from_str(s, out);
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Footnote(inner) => {
                collect_cjk_ext_b_from_inlines(inner, out);
            }
            Inline::Ruby { base, annotation } => {
                collect_cjk_ext_b_from_str(base, out);
                collect_cjk_ext_b_from_str(annotation, out);
            }
            Inline::LineBreak => {}
        }
    }
}

fn collect_cjk_ext_b_from_blocks(blocks: &[Block], out: &mut Vec<char>) {
    for block in blocks {
        if out.len() >= 16 {
            return;
        }
        match block {
            Block::Paragraph(inlines)
            | Block::Heading {
                content: inlines, ..
            } => {
                collect_cjk_ext_b_from_inlines(inlines, out);
            }
            Block::BlockQuote(inner) => collect_cjk_ext_b_from_blocks(inner, out),
            Block::List { items, .. } => {
                for it in items {
                    collect_cjk_ext_b_from_inlines(it, out);
                }
            }
            Block::Table { headers, rows } => {
                for h in headers {
                    collect_cjk_ext_b_from_inlines(h, out);
                }
                for r in rows {
                    for c in r {
                        collect_cjk_ext_b_from_inlines(c, out);
                    }
                }
            }
            Block::Image { caption, .. } => {
                if let Some(c) = caption {
                    collect_cjk_ext_b_from_str(c, out);
                }
            }
            Block::SceneBreak => {}
        }
    }
}

fn collect_cjk_ext_b_chars(nodes: &[&LiteraryNode]) -> Vec<char> {
    let mut out = Vec::new();
    for n in nodes {
        collect_cjk_ext_b_from_str(&n.title, &mut out);
        collect_cjk_ext_b_from_blocks(&n.blocks, &mut out);
        if out.len() >= 16 {
            break;
        }
    }
    out
}

struct QuireWorld<'a> {
    library: &'a LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: FileId,
    source: Source,
    files: HashMap<FileId, Bytes>,
}

impl<'a> QuireWorld<'a> {
    fn new(
        library: &'a LazyHash<Library>,
        markup: String,
        fonts: &FontRegistry,
        virtual_files: HashMap<String, Vec<u8>>,
    ) -> Self {
        let main = project_file_id("/main.typ");
        let source = Source::new(main, markup);
        let mut files = HashMap::with_capacity(virtual_files.len());
        for (path, bytes) in virtual_files {
            files.insert(project_file_id(&path), Bytes::new(bytes));
        }
        Self {
            library,
            book: fonts.book.clone(),
            fonts: fonts.fonts.clone(),
            main,
            source,
            files,
        }
    }
}

impl World for QuireWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            return Ok(Bytes::from_string(self.source.text().to_owned()));
        }
        self.files
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        Datetime::from_ymd(2026, 11, 25)
    }
}

fn project_file_id(path: &str) -> FileId {
    let vpath = VirtualPath::new(path).expect("valid virtual path");
    RootedPath::new(VirtualRoot::Project, vpath).intern()
}

/// Prepared virtual asset metadata passed into Typst markup generation.
#[derive(Debug, Clone)]
pub struct PreparedAsset {
    pub vpath: String,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
}

/// Result of compiling a single physical book through Typst.
#[derive(Clone)]
pub struct CompiledBook {
    pub pdf_bytes: Vec<u8>,
    pub diagnostics: BookDiagnostics,
    pub warnings: Vec<String>,
    pub typst_compile_pages: usize,
}

/// Compiles a `PhysicalBook` directly via embedded Rust `typst`, extracts exact
/// layout diagnostics from the `PagedDocument`, and exports PDF bytes.
pub fn compile_book(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    imposition: &ImpositionSpec,
) -> Result<CompiledBook, TypesetError> {
    compile_book_with_images(
        work,
        book,
        fonts,
        extra_assets,
        &BTreeMap::new(),
        imposition,
    )
}

/// Fast calibration compile (no PDF export) returning exact page count for a sample slice.
pub fn measure_sample_pages(
    work: &Work,
    sample_node_ids: &[NodeId],
    layout: &LayoutSpec,
    fonts: &FontRegistry,
) -> Result<usize, TypesetError> {
    let library = new_library();
    measure_sample_pages_with_library(work, sample_node_ids, layout, fonts, &library)
}

/// Fast calibration compile reusing a cached Typst `Library`.
pub fn measure_sample_pages_with_library(
    work: &Work,
    sample_node_ids: &[NodeId],
    layout: &LayoutSpec,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
) -> Result<usize, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let mut sample_layout = layout.clone();
    sample_layout.include_title_page = false;
    let book = PhysicalBook {
        id: 0,
        title: work.metadata.title.clone(),
        subtitle: None,
        author_line: work.metadata.authors.first().cloned(),
        node_ids: sample_node_ids.to_vec(),
        toc: Default::default(),
        layout: sample_layout,
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: crate::model::DEFAULT_PAPER_CALIPER_MM,
    };
    let nodes: Vec<&LiteraryNode> = sample_node_ids
        .iter()
        .filter_map(|&id| work.find_node(id))
        .collect();
    let markup = generate_typst_source_with_options(
        work,
        &book,
        &nodes,
        &HashMap::new(),
        &BTreeMap::new(),
        true,
        Some(fonts),
        &BTreeSet::new(),
    );
    let world = QuireWorld::new(library, markup, fonts, HashMap::new());
    let document = typst::compile::<PagedDocument>(&world)
        .output
        .map_err(|errs| {
            TypesetError::Compile(
                errs.into_iter()
                    .map(|e| e.message.to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        })?;
    let pages = document.pages().len();
    drop(document);
    evict_typst_cache();
    Ok(pages)
}

/// Fast single-chapter preview rendered with the exact volume typography settings
/// (margins, font, leading, drop caps, heading style, running headers, image overrides).
/// Compiles only the chosen chapter (truncating giant single-file chapters safely for fast
/// bounded previews) and exports at most `max_pages` (1..=20) as vector SVG or PDF.
#[allow(clippy::too_many_arguments)]
pub fn preview_chapter(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    format: PreviewFormat,
) -> Result<ChapterPreview, TypesetError> {
    preview_chapter_with_profile(
        work,
        book,
        node,
        fonts,
        library,
        extra_assets,
        image_overrides,
        max_pages,
        format,
        MemoryProfile::Balanced,
    )
}

/// Fast single-chapter preview honoring the caller's `MemoryProfile` cache policy.
#[allow(clippy::too_many_arguments)]
pub fn preview_chapter_with_profile(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    preview_chapter_window_with_profile(
        work,
        book,
        node,
        fonts,
        library,
        extra_assets,
        image_overrides,
        max_pages,
        0,
        format,
        memory_profile,
    )
}

/// Fast single-chapter sliding-window preview starting at 0-based `page_offset`
/// and honoring the caller's `MemoryProfile` cache policy.
#[allow(clippy::too_many_arguments)]
pub fn preview_chapter_window_with_profile(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    page_offset: usize,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }

    let mut preview_layout = book.layout.clone();
    preview_layout.include_title_page = false;

    let preview_book = PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        author_line: book.author_line.clone(),
        node_ids: vec![node.id],
        toc: Default::default(),
        layout: preview_layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    };

    // Guard against giant monolithic single-chapter EPUBs (e.g. a 2.7M-word XHTML) so
    // `preview_chapter` never OOMs, while preserving exact stable page counts for normal
    // chapters (up to MAX_PREVIEW_BLOCKS / MAX_PREVIEW_WORDS) and sliding forward cleanly
    // when a giant chapter is browsed past its opening blocks.
    let target_pages_clamped = max_pages.clamp(1, 20);
    let end_target = page_offset.saturating_add(target_pages_clamped);
    let est_full_pages = crate::structure::estimate_node_pages(node, &preview_book.layout);
    let exceeds_single_shot_budget =
        node.blocks.len() > MAX_PREVIEW_BLOCKS || node.word_count() > MAX_PREVIEW_WORDS;
    let (sliced_node_owned, was_truncated, approx_page_base, stable_total_est) =
        if exceeds_single_shot_budget {
            let body_h_pt = ((preview_book.layout.trim_height_mm
                - preview_book.layout.margin_top_mm
                - preview_book.layout.margin_bottom_mm)
                * (72.0 / 25.4))
                .max(12.0);
            let line_step = preview_book
                .layout
                .leading_pt
                .max(preview_book.layout.font_size_pt)
                .max(4.0);
            let lines_per_page = (body_h_pt / line_step).max(1.0);
            // Keep 2 pages of lead-in before `page_offset` so page breaks settle before the window.
            let skip_pages_goal = page_offset.saturating_sub(2);
            let skip_line_goal = skip_pages_goal as f64 * lines_per_page;

            let mut start_idx = 0usize;
            let mut skipped_lines = 0.0f64;
            if skip_pages_goal > 0 {
                for (i, blk) in node.blocks.iter().enumerate() {
                    let blk_lines =
                        crate::structure::estimate_block_lines(blk, &preview_book.layout);
                    if skipped_lines + blk_lines > skip_line_goal {
                        start_idx = i;
                        break;
                    }
                    skipped_lines += blk_lines;
                    start_idx = i + 1;
                }
                if start_idx >= node.blocks.len() {
                    start_idx = node.blocks.len().saturating_sub(1);
                }
            }
            let page_base = if start_idx == 0 {
                0
            } else {
                (skipped_lines / lines_per_page).floor() as usize
            };
            let window_line_budget =
                ((end_target.saturating_sub(page_base)) as f64 + 6.0) * lines_per_page;

            let mut kept_blocks = Vec::new();
            let mut acc_lines = 0.0f64;
            let mut acc_words = 0usize;
            for blk in &node.blocks[start_idx..] {
                if !kept_blocks.is_empty()
                    && (kept_blocks.len() >= MAX_PREVIEW_BLOCKS
                        || acc_words >= MAX_PREVIEW_WORDS
                        || (kept_blocks.len() >= 12 && acc_lines >= window_line_budget))
                {
                    break;
                }
                acc_lines += crate::structure::estimate_block_lines(blk, &preview_book.layout);
                acc_words = acc_words.saturating_add(blk.word_count());
                kept_blocks.push(blk.clone());
            }
            let truncated = start_idx > 0 || kept_blocks.len() < node.blocks.len();
            let stable_est = (est_full_pages.ceil() as usize).max(1);
            (
                Some(LiteraryNode {
                    id: node.id,
                    kind: node.kind,
                    title: node.title.clone(),
                    blocks: kept_blocks,
                    children: Vec::new(),
                }),
                truncated,
                page_base,
                Some(stable_est),
            )
        } else {
            (None, false, 0, None)
        };
    let effective_node = sliced_node_owned.as_ref().unwrap_or(node);

    let needed = collect_needed_assets(effective_node, &preview_book.layout);
    let (virtual_files, prepared_assets, bad_assets) =
        prepare_virtual_assets(&work.assets, extra_assets, image_overrides, Some(&needed));

    // Never spend preview pages on outer Volume/Part half-title dividers; preview the chapter itself.
    let markup = generate_typst_source_with_options(
        work,
        &preview_book,
        &[effective_node],
        &prepared_assets,
        image_overrides,
        false,
        Some(fonts),
        &BTreeSet::new(),
    );
    let world = QuireWorld::new(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let mut warnings = collect_content_warnings(
        work,
        &preview_book,
        &[effective_node],
        false,
        fonts,
        image_overrides,
        &bad_assets,
    );
    if was_truncated {
        warnings.push(format!(
            "chapter exceeded preview budget and was truncated to its opening {} blocks for fast preview",
            effective_node.blocks.len()
        ));
    }
    let mut seen_typst_warnings = HashSet::new();
    for w in warned.warnings {
        let msg = w.message.to_string();
        if seen_typst_warnings.insert(msg.clone()) {
            warnings.push(msg);
        }
    }
    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    detect_line_overflows(&document, &preview_book.layout, &mut warnings);

    let slice_pages = document.pages().len();
    let total_chapter_pages = stable_total_est
        .map(|est| est.max(approx_page_base.saturating_add(slice_pages)))
        .unwrap_or(slice_pages);
    let local_offset = if slice_pages == 0 {
        0
    } else {
        page_offset
            .saturating_sub(approx_page_base)
            .min(slice_pages.saturating_sub(1))
    };
    let effective_offset = approx_page_base.saturating_add(local_offset);
    let remaining = slice_pages.saturating_sub(local_offset);
    let limit = target_pages_clamped.min(remaining.max(1));

    let res = match format {
        PreviewFormat::Svg => {
            let opts = SvgOptions::default();
            let pages: Vec<String> = document
                .pages()
                .iter()
                .skip(local_offset)
                .take(limit)
                .map(|page| typst_svg::svg(page, &opts))
                .collect();
            let count = pages.len();
            Ok((pages, None, count))
        }
        PreviewFormat::Pdf => {
            let start_1 = NonZeroUsize::new(local_offset + 1);
            let end_1 = NonZeroUsize::new((local_offset + limit).min(slice_pages.max(1)));
            let pdf_options = PdfOptions {
                ident: Smart::Auto,
                creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
                page_ranges: Some(PageRanges::new(vec![start_1..=end_1])),
                tagged: false,
                ..PdfOptions::default()
            };
            typst_pdf::pdf(&document, &pdf_options)
                .map(|bytes| (Vec::new(), Some(bytes), remaining.min(limit)))
                .map_err(|errs| {
                    let joined = errs
                        .into_iter()
                        .map(|e| e.message.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    TypesetError::PdfExport(joined)
                })
        }
    };
    drop(document);
    memory_profile.evict_typst_cache();
    let (svgs, pdf_bytes, rendered_pages) = res?;

    Ok(ChapterPreview {
        node_id: node.id,
        title: node.title.clone(),
        format,
        page_offset: effective_offset,
        total_chapter_pages,
        rendered_pages,
        truncated: was_truncated
            || effective_offset.saturating_add(rendered_pages) < total_chapter_pages,
        svgs,
        pdf_bytes,
        warnings,
    })
}

/// Fast single-page preview of a literary container's printed half-title divider page
/// (Book / Part / Volume), honoring custom `divider_page_assets` when configured.
#[allow(clippy::too_many_arguments)]
pub fn preview_divider_page_with_profile(
    work: &Work,
    book: &PhysicalBook,
    container: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let mut preview_layout = book.layout.clone();
    preview_layout.include_title_page = false;
    preview_layout.include_end_page = false;
    let preview_book = PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        author_line: book.author_line.clone(),
        node_ids: vec![container.id],
        toc: Default::default(),
        layout: preview_layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    };

    let mut needed = HashSet::new();
    if let Some(aid) = preview_book.layout.divider_page_assets.get(&container.id) {
        needed.insert(aid.clone());
    }
    let (virtual_files, prepared_assets, bad_assets) =
        prepare_virtual_assets(&work.assets, extra_assets, image_overrides, Some(&needed));

    let depth = (work.ancestor_containers(container.id).len() + 1).min(2);
    let mut markup = generate_typst_source_with_options(
        work,
        &preview_book,
        &[],
        &prepared_assets,
        image_overrides,
        false,
        Some(fonts),
        &BTreeSet::new(),
    );
    emit_divider_page(
        &mut markup,
        container.id,
        &container.title,
        depth,
        false,
        &preview_book.layout,
        &prepared_assets,
        "",
    );

    let world = QuireWorld::new(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let mut warnings = Vec::new();
    if let Some(aid) = preview_book.layout.divider_page_assets.get(&container.id)
        && let Some(reason) = bad_assets.get(aid)
    {
        warnings.push(format!(
            "unreadable divider_page_asset '{}' ({reason}); fell back to typographic divider",
            aid.0
        ));
    }
    let mut seen_typst_warnings = HashSet::new();
    for w in warned.warnings {
        let msg = w.message.to_string();
        if seen_typst_warnings.insert(msg.clone()) {
            warnings.push(msg);
        }
    }
    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    let res = match format {
        PreviewFormat::Svg => {
            let opts = SvgOptions::default();
            let pages: Vec<String> = document
                .pages()
                .iter()
                .take(1)
                .map(|page| typst_svg::svg(page, &opts))
                .collect();
            let count = pages.len();
            Ok((pages, None, count))
        }
        PreviewFormat::Pdf => {
            let pdf_options = PdfOptions {
                ident: Smart::Auto,
                creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
                page_ranges: Some(PageRanges::new(vec![
                    NonZeroUsize::new(1)..=NonZeroUsize::new(1),
                ])),
                tagged: false,
                ..PdfOptions::default()
            };
            typst_pdf::pdf(&document, &pdf_options)
                .map(|bytes| (Vec::new(), Some(bytes), 1))
                .map_err(|errs| {
                    let joined = errs
                        .into_iter()
                        .map(|e| e.message.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    TypesetError::PdfExport(joined)
                })
        }
    };
    drop(document);
    memory_profile.evict_typst_cache();
    let (svgs, pdf_bytes, rendered_pages) = res?;

    Ok(ChapterPreview {
        node_id: container.id,
        title: container.title.clone(),
        format,
        page_offset: 0,
        total_chapter_pages: rendered_pages.max(1),
        rendered_pages,
        truncated: false,
        svgs,
        pdf_bytes,
        warnings,
    })
}

/// Full compilation entrypoint applying per-image print overrides (grayscale, levels, plate placement).
pub fn compile_book_with_images(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
) -> Result<CompiledBook, TypesetError> {
    let library = new_library();
    compile_book_with_library(
        work,
        book,
        fonts,
        &library,
        extra_assets,
        image_overrides,
        imposition,
    )
}

/// Full compilation entrypoint reusing a cached Typst `Library`.
pub fn compile_book_with_library(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
) -> Result<CompiledBook, TypesetError> {
    compile_book_with_library_profile(
        work,
        book,
        fonts,
        library,
        extra_assets,
        image_overrides,
        imposition,
        MemoryProfile::Balanced,
    )
}

/// Full compilation entrypoint reusing a cached Typst `Library` and honoring `MemoryProfile`.
#[allow(clippy::too_many_arguments)]
pub fn compile_book_with_library_profile(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    memory_profile: MemoryProfile,
) -> Result<CompiledBook, TypesetError> {
    compile_book_with_library_limits(
        work,
        book,
        fonts,
        library,
        extra_assets,
        image_overrides,
        imposition,
        memory_profile,
        None,
        &BTreeSet::new(),
    )
}

/// Full compilation entrypoint allowing an explicit actual-page ceiling override
/// (`Some(0)` = unlimited; `Some(n)` = cap at `n` pages; `None` = profile default).
/// `continued_containers` lists literary containers this book continues from an earlier
/// volume (see `Project::containers_continued_in`); their divider pages are not repeated.
#[allow(clippy::too_many_arguments)]
pub fn compile_book_with_library_limits(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    memory_profile: MemoryProfile,
    max_actual_pages_override: Option<usize>,
    continued_containers: &BTreeSet<NodeId>,
) -> Result<CompiledBook, TypesetError> {
    let (document, diagnostics, warnings) = compile_document_with_library_limits(
        work,
        book,
        fonts,
        library,
        extra_assets,
        image_overrides,
        imposition,
        memory_profile,
        max_actual_pages_override,
        continued_containers,
    )?;

    let pdf_options = PdfOptions {
        ident: Smart::Auto,
        creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
        tagged: false,
        ..PdfOptions::default()
    };
    let pdf_res = typst_pdf::pdf(&document, &pdf_options).map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::PdfExport(joined)
    });

    let typst_compile_pages = document.pages().len();
    drop(document);
    memory_profile.evict_typst_cache();
    let pdf_bytes = pdf_res?;
    Ok(CompiledBook {
        pdf_bytes,
        diagnostics,
        warnings,
        typst_compile_pages,
    })
}

/// Compiles to a Typst `PagedDocument` and runs frame diagnostics (also usable by tests to inspect
/// exact laid-out text baselines, coordinates, and spacing directly).
pub fn compile_document_with_library(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    compile_document_with_library_profile(
        work,
        book,
        fonts,
        library,
        extra_assets,
        image_overrides,
        imposition,
        MemoryProfile::Balanced,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compile_document_with_library_profile(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    memory_profile: MemoryProfile,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    compile_document_with_library_limits(
        work,
        book,
        fonts,
        library,
        extra_assets,
        image_overrides,
        imposition,
        memory_profile,
        None,
        &BTreeSet::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compile_document_with_library_limits(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    memory_profile: MemoryProfile,
    max_actual_pages_override: Option<usize>,
    continued_containers: &BTreeSet<NodeId>,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }

    let expanded_ids = work
        .expand_node_ids(&book.node_ids)
        .unwrap_or_else(|_| book.node_ids.clone());
    let mut titles_by_id: HashMap<NodeId, String> = HashMap::new();
    let mut nodes: Vec<&LiteraryNode> = Vec::with_capacity(expanded_ids.len());
    for id in expanded_ids {
        if let Some(node) = work.find_node(id) {
            titles_by_id.insert(id, node.title.clone());
            nodes.push(node);
        }
    }

    let needed_assets = collect_book_needed_assets(book, &nodes);
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets(
        &work.assets,
        extra_assets,
        image_overrides,
        Some(&needed_assets),
    );

    let markup = generate_typst_source_with_options(
        work,
        book,
        &nodes,
        &prepared_assets,
        image_overrides,
        true,
        Some(fonts),
        continued_containers,
    );
    let world = QuireWorld::new(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);

    let mut warnings = collect_content_warnings(
        work,
        book,
        &nodes,
        true,
        fonts,
        image_overrides,
        &bad_assets,
    );
    let mut seen_typst_warnings = HashSet::new();
    for w in warned.warnings {
        let msg = w.message.to_string();
        if seen_typst_warnings.insert(msg.clone()) {
            warnings.push(msg);
        }
    }

    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    let max_actual_pages = match max_actual_pages_override {
        Some(0) => usize::MAX,
        Some(limit) => limit,
        None => memory_profile.max_actual_compile_pages(),
    };
    if document.pages().len() > max_actual_pages {
        let pages = document.pages().len();
        drop(document);
        evict_typst_cache();
        return Err(TypesetError::PageLimitExceeded {
            pages,
            max_pages: max_actual_pages,
        });
    }

    let diagnostics = analyze_document(
        &document,
        book,
        &nodes,
        &titles_by_id,
        &work.assets,
        image_overrides,
        imposition,
        warnings.clone(),
    );
    Ok((document, diagnostics, warnings))
}

fn is_hebrew_letter(ch: char) -> bool {
    matches!(ch as u32, 0x05D0..=0x05EA)
}

fn is_rtl_script_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0590..=0x05FF // Hebrew
            | 0x0600..=0x06FF // Arabic
            | 0x0700..=0x077F // Syriac & Arabic Supplement
            | 0x0780..=0x07BF // Thaana
            | 0x07C0..=0x07FF // NKo
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB1D..=0xFDFF // Hebrew & Arabic Presentation Forms-A
            | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
    )
}

fn is_cursive_joining_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0600..=0x06FF // Arabic
            | 0x0700..=0x077F // Syriac & Arabic Supplement
            | 0x07C0..=0x07FF // NKo
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB50..=0xFDFF // Arabic Presentation Forms-A
            | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
    )
}

fn first_alphabetic_char(inlines: &[Inline]) -> Option<char> {
    for inline in inlines {
        match inline {
            Inline::Text(s) => {
                for ch in s.chars() {
                    if !ch.is_whitespace() {
                        return ch.is_alphabetic().then_some(ch);
                    }
                }
            }
            Inline::Emphasis(ch) | Inline::Strong(ch) => {
                if let Some(c) = first_alphabetic_char(ch) {
                    return Some(c);
                }
            }
            _ => return None,
        }
    }
    None
}

fn collect_content_warnings(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    emit_dividers: bool,
    fonts: &FontRegistry,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<String> {
    let layout = &book.layout;
    // Filter out any legacy static CJK LTR-default hint saved inside older `.quire` archives
    // once the user has switched the volume to right-bound or RTL layout.
    let mut out: Vec<String> = work
        .import_warnings
        .iter()
        .filter(|w| {
            !(w.contains("has no OPF page-progression-direction")
                && (layout.page_direction == PageDirection::Rtl
                    || layout.text_direction == TextDirection::Rtl))
        })
        .cloned()
        .collect();

    if let Some(ref sb_id) = layout.scene_break_asset
        && let Some(reason) = bad_assets.get(sb_id)
    {
        out.push(format!(
            "unreadable scene_break_asset '{}' ({reason}); fell back to text scene break",
            sb_id.0
        ));
    }
    if layout.include_title_page
        && let Some(ref tp_id) = layout.title_page_asset
        && let Some(reason) = bad_assets.get(tp_id)
    {
        out.push(format!(
            "unreadable title_page_asset '{}' ({reason}); fell back to typographic title page",
            tp_id.0
        ));
    }
    if layout.include_end_page
        && let Some(ref ep_id) = layout.end_page_asset
        && let Some(reason) = bad_assets.get(ep_id)
    {
        out.push(format!(
            "unreadable end_page_asset '{}' ({reason}); fell back to typographic end page",
            ep_id.0
        ));
    }
    if emit_dividers {
        for (nid, aid) in &layout.divider_page_assets {
            if let Some(reason) = bad_assets.get(aid) {
                out.push(format!(
                    "unreadable divider_page_asset '{}' for node {} ({reason}); fell back to typographic divider",
                    aid.0, nid.0
                ));
            }
        }
    }
    if let DropCapStyle::WoodcutImages {
        ref assets_by_letter,
        ..
    } = layout.drop_cap
    {
        for (ch, aid) in assets_by_letter {
            if let Some(reason) = bad_assets.get(aid) {
                out.push(format!(
                    "unreadable woodcut drop-cap asset '{}' for letter '{ch}' ({reason}); fell back to regular opening paragraph",
                    aid.0
                ));
            }
        }
    }
    let body_family = layout.font_family.trim();
    let has_body_family = fonts.has_family(body_family);
    if !has_body_family {
        out.push(format!(
            "requested font '{body_family}' is not loaded (loaded: {}); Typst fell back to another font",
            fonts.families().join(", ")
        ));
    }
    if let DropCapStyle::Typographic {
        font_family: Some(ref dc_font),
        ..
    } = layout.drop_cap
    {
        let dc_trimmed = dc_font.trim();
        if !dc_trimmed.is_empty() && !fonts.has_family(dc_trimmed) {
            out.push(format!(
                "requested drop-cap font '{dc_trimmed}' is not loaded; Typst fell back to another font"
            ));
        }
    }

    struct ContentScan<'a> {
        fonts: &'a FontRegistry,
        work: &'a Work,
        image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
        bad_assets: &'a HashMap<AssetId, String>,
        uses_bold: bool,
        uses_italic: bool,
        uses_scene_break: bool,
        rtl_letters: usize,
        ltr_letters: usize,
        checked_chars: HashSet<char>,
        missing_chars: Vec<char>,
        missing_total: usize,
        warned_svgs: HashSet<AssetId>,
        warned_bad: HashSet<AssetId>,
        warnings: Vec<String>,
    }

    impl ContentScan<'_> {
        fn scan_str(&mut self, s: &str, count_script: bool) {
            for ch in s.chars() {
                if ch.is_whitespace()
                    || ch.is_control()
                    || matches!(ch, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}')
                {
                    continue;
                }
                if count_script && ch.is_alphabetic() {
                    if is_rtl_script_char(ch) {
                        self.rtl_letters += 1;
                    } else {
                        self.ltr_letters += 1;
                    }
                }
                if self.checked_chars.insert(ch) && !self.fonts.has_glyph(ch) {
                    self.missing_total += 1;
                    if self.missing_chars.len() < 6 {
                        self.missing_chars.push(ch);
                    }
                }
            }
        }

        fn scan_inlines(&mut self, inlines: &[Inline]) {
            for inline in inlines {
                match inline {
                    Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                        self.scan_str(s, true);
                    }
                    Inline::Ruby { base, annotation } => {
                        self.scan_str(base, true);
                        self.scan_str(annotation, false);
                    }
                    Inline::Emphasis(ch) => {
                        self.uses_italic = true;
                        self.scan_inlines(ch);
                    }
                    Inline::Strong(ch) => {
                        self.uses_bold = true;
                        self.scan_inlines(ch);
                    }
                    Inline::Footnote(ch) => self.scan_inlines(ch),
                    Inline::LineBreak => {}
                }
            }
        }

        fn scan_blocks(&mut self, node_title: &str, blocks: &[Block]) {
            for block in blocks {
                match block {
                    Block::Paragraph(inlines)
                    | Block::Heading {
                        content: inlines, ..
                    } => self.scan_inlines(inlines),
                    Block::SceneBreak => {
                        self.uses_scene_break = true;
                    }
                    Block::BlockQuote(inner) => self.scan_blocks(node_title, inner),
                    Block::List { items, .. } => {
                        for item in items {
                            self.scan_inlines(item);
                        }
                    }
                    Block::Table { headers, rows } => {
                        if !headers.is_empty() {
                            self.uses_bold = true;
                        }
                        for cell in headers {
                            self.scan_inlines(cell);
                        }
                        for row in rows {
                            for cell in row {
                                self.scan_inlines(cell);
                            }
                        }
                    }
                    Block::Image {
                        asset_id, caption, ..
                    } => {
                        let spec = self.image_overrides.get(asset_id);
                        let hidden = spec.is_some_and(|s| s.placement == ImagePlacement::Hidden);
                        if !hidden {
                            if let Some(ov_cap) = spec
                                .and_then(|s| s.caption_override.as_deref())
                                .filter(|c| !c.trim().is_empty())
                            {
                                self.scan_str(ov_cap, false);
                            } else if let Some(c) = caption {
                                self.scan_str(c, false);
                            }
                        }
                        if !hidden
                            && let Some(reason) = self.bad_assets.get(asset_id)
                            && self.warned_bad.insert(asset_id.clone())
                        {
                            self.warnings.push(format!(
                                "unreadable image '{}' in '{}' ({reason}); skipped with placeholder — replace asset or set placement to 'hidden'",
                                asset_id.0, node_title
                            ));
                        }
                        if let Some(asset) = self.work.assets.get(asset_id)
                            && asset.mime.eq_ignore_ascii_case("image/svg+xml")
                            && let Some(spec) = spec
                            && (spec.grayscale
                                || (spec.contrast - 1.0).abs() > 1e-3
                                || spec.brightness.abs() > 1e-3)
                            && self.warned_svgs.insert(asset_id.clone())
                        {
                            self.warnings.push(format!(
                                "vector SVG '{}' ignores grayscale/levels raster settings and will print in its original SVG colors",
                                asset_id.0
                            ));
                        }
                    }
                }
            }
        }
    }

    let mut scan = ContentScan {
        fonts,
        work,
        image_overrides,
        bad_assets,
        uses_bold: false,
        uses_italic: false,
        uses_scene_break: false,
        rtl_letters: 0,
        ltr_letters: 0,
        checked_chars: HashSet::with_capacity(256),
        missing_chars: Vec::new(),
        missing_total: 0,
        warned_svgs: HashSet::new(),
        warned_bad: HashSet::new(),
        warnings: out,
    };

    // Scan rendered front-matter / chrome strings: title, subtitle, author, TOC title, container dividers.
    scan.scan_str(&book.title, false);
    if let Some(ref sub) = book.subtitle {
        scan.scan_str(sub, false);
    }
    let author_str = book
        .author_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| work.metadata.authors.first().map(String::as_str));
    if let Some(author) = author_str {
        scan.scan_str(author, false);
    }
    if book.toc.enabled {
        scan.scan_str(&book.toc.title, false);
    }
    if emit_dividers {
        let mut seen_dividers = HashSet::new();
        for node in nodes {
            for anc in work.ancestor_titles(node.id).into_iter().take(2) {
                if seen_dividers.insert(anc.clone()) {
                    scan.scan_str(&anc, false);
                }
            }
        }
        if layout.include_end_page && layout.end_page_asset.is_none() {
            let (end_title, end_sub) = resolve_end_page_lines(book);
            scan.scan_str(&end_title, false);
            if let Some(ref sub) = end_sub {
                scan.scan_str(sub, false);
            }
        }
    }

    let mut skipped_cursive_drop_cap = false;
    for node in nodes {
        scan.scan_str(&node.title, false);
        scan.scan_blocks(&node.title, &node.blocks);
        let has_dc = !matches!(layout.drop_cap, DropCapStyle::None)
            || layout
                .chapter_overrides
                .get(&node.id)
                .and_then(|o| o.drop_cap_asset.as_ref())
                .is_some();
        if has_dc
            && !skipped_cursive_drop_cap
            && let Some(Block::Paragraph(inlines)) = node
                .blocks
                .iter()
                .find(|b| matches!(b, Block::Paragraph(_)))
            && first_alphabetic_char(inlines).is_some_and(is_cursive_joining_char)
        {
            skipped_cursive_drop_cap = true;
        }
    }
    if scan.uses_scene_break && layout.scene_break_asset.is_none() {
        scan.scan_str(&layout.scene_break_glyph, false);
    }

    let mut out = scan.warnings;
    if skipped_cursive_drop_cap {
        out.push(
            "drop_cap skipped on chapter(s) starting with cursive-joining script (e.g. Arabic) to preserve letter joining and line alignment"
                .into(),
        );
    }

    let eff_lang = work.effective_language().unwrap_or("");
    if is_rtl_language(eff_lang) && layout.text_direction == TextDirection::Ltr {
        out.push(format!(
            "book language '{eff_lang}' is right-to-left, but text_direction is set to 'ltr'; set text_direction: 'rtl' and page_direction: 'rtl' for proper shaping and right-bound binding"
        ));
    } else if layout.text_direction == TextDirection::Ltr
        && scan.rtl_letters >= 50
        && scan.rtl_letters > scan.ltr_letters.saturating_mul(4)
    {
        out.push(format!(
            "body text is predominantly right-to-left script ({} RTL vs {} LTR letters), but text_direction is 'ltr'; set text_direction: 'rtl' and page_direction: 'rtl' for proper shaping and right-bound binding",
            scan.rtl_letters, scan.ltr_letters
        ));
    } else if layout.text_direction == TextDirection::Rtl
        && scan.ltr_letters >= 50
        && scan.ltr_letters > scan.rtl_letters.saturating_mul(4)
    {
        out.push(format!(
            "text_direction is 'rtl', but body text is predominantly left-to-right script ({} LTR vs {} RTL letters); punctuation and alignment may misbehave",
            scan.ltr_letters, scan.rtl_letters
        ));
    }

    if layout.text_direction == TextDirection::Rtl && layout.page_direction == PageDirection::Ltr {
        out.push(
            "text_direction is 'rtl' while page_direction is 'ltr' (left-bound); RTL books normally use right-bound pages (page_direction: 'rtl')"
                .into(),
        );
    } else if layout.text_direction == TextDirection::Ltr
        && layout.page_direction == PageDirection::Rtl
        && !is_cjk_traditionally_vertical_language(eff_lang)
    {
        out.push(
            "text_direction is 'ltr' while page_direction is 'rtl' (right-bound); verify this binding direction is intentional"
                .into(),
        );
    }
    if is_cjk_traditionally_vertical_language(eff_lang)
        && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
        && work.source_page_direction.is_none()
        && layout.page_direction == PageDirection::Ltr
        && layout.text_direction == TextDirection::Ltr
    {
        out.push(format!(
            "book language '{eff_lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout — set page_direction: 'rtl' if you prefer right-bound pages"
        ));
    }
    if has_body_family && scan.uses_bold && !fonts.family_has_bold(body_family) {
        out.push(format!(
            "font family '{body_family}' has no bold face loaded; bold text will render in regular weight or fall back to another font"
        ));
    }
    if has_body_family && scan.uses_italic && !fonts.family_has_italic(body_family) {
        out.push(format!(
            "font family '{body_family}' has no italic face loaded; italic text will render in regular style or fall back to another font"
        ));
    }
    if scan.missing_total > 0 {
        let samples: String = scan
            .missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        out.push(format!(
            "{} distinct character(s) have no glyph in loaded fonts (e.g. {samples}) and may render blank/tofu; register a font covering these scripts via File → Fonts & Ornaments (or MCP local_assets)",
            scan.missing_total
        ));
    }

    out
}

type PreparedAssetsBundle = (
    HashMap<String, Vec<u8>>,
    HashMap<AssetId, PreparedAsset>,
    HashMap<AssetId, String>,
);

fn prepare_virtual_assets(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    filter: Option<&HashSet<AssetId>>,
) -> PreparedAssetsBundle {
    let mut virtual_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut prepared: HashMap<AssetId, PreparedAsset> = HashMap::new();
    let mut bad_assets: HashMap<AssetId, String> = HashMap::new();
    let mut seq = 0usize;

    for store in [work_assets, extra_assets] {
        for (id, asset) in &store.items {
            if prepared.contains_key(id) || bad_assets.contains_key(id) {
                continue;
            }
            if let Some(allowed) = filter
                && !allowed.contains(id)
            {
                continue;
            }
            let spec = image_overrides.get(id).cloned().unwrap_or_default();
            if spec.placement == ImagePlacement::Hidden {
                continue;
            }
            let dims = match validate_image_bytes(&asset.mime, &asset.bytes) {
                Ok(d) => d,
                Err(reason) => {
                    bad_assets.insert(id.clone(), reason);
                    continue;
                }
            };
            let (mime, bytes) = prepare_image_for_print(asset, &spec);
            let ext = mime_to_ext(&mime);
            seq += 1;
            let vpath = format!("/assets/a{seq:04}.{ext}");
            prepared.insert(
                id.clone(),
                PreparedAsset {
                    vpath: vpath.clone(),
                    width_px: dims.map(|(w, _)| w),
                    height_px: dims.map(|(_, h)| h),
                },
            );
            virtual_files.insert(vpath, bytes);
        }
    }
    (virtual_files, prepared, bad_assets)
}

fn collect_book_needed_assets(book: &PhysicalBook, nodes: &[&LiteraryNode]) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    let layout = &book.layout;
    if layout.include_title_page
        && let Some(ref tp) = layout.title_page_asset
    {
        ids.insert(tp.clone());
    }
    if layout.include_end_page
        && let Some(ref ep) = layout.end_page_asset
    {
        ids.insert(ep.clone());
    }
    for asset_id in layout.divider_page_assets.values() {
        ids.insert(asset_id.clone());
    }
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    for node in nodes {
        if let Some(ov) = layout.chapter_overrides.get(&node.id)
            && let Some(ref dc) = ov.drop_cap_asset
        {
            ids.insert(dc.clone());
        }
        collect_block_assets(&node.blocks, &mut ids);
    }
    ids
}

fn collect_needed_assets(node: &LiteraryNode, layout: &LayoutSpec) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let Some(ov) = layout.chapter_overrides.get(&node.id)
        && let Some(ref dc) = ov.drop_cap_asset
    {
        ids.insert(dc.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    collect_block_assets(&node.blocks, &mut ids);
    ids
}

fn collect_block_assets(blocks: &[Block], out: &mut HashSet<AssetId>) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                out.insert(asset_id.clone());
            }
            Block::BlockQuote(inner) => collect_block_assets(inner, out),
            _ => {}
        }
    }
}

/// Generates clean, self-contained Typst markup (zero external Typst packages).
pub fn generate_typst_source(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> String {
    generate_typst_source_with_options(
        work,
        book,
        nodes,
        prepared_assets,
        image_overrides,
        true,
        None,
        &BTreeSet::new(),
    )
}

#[allow(clippy::too_many_arguments)]
fn generate_typst_source_with_options(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    emit_dividers: bool,
    fonts: Option<&FontRegistry>,
    continued_containers: &BTreeSet<NodeId>,
) -> String {
    let l = &book.layout;
    let mut out = String::with_capacity(64 * 1024);

    let header_left = book
        .author_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| work.metadata.authors.first().map(String::as_str))
        .unwrap_or(&book.title);

    let min_numbered_page: usize = if l.include_title_page { 3 } else { 1 };
    let cost_pct = if l.widow_orphan_control { "100%" } else { "0%" };

    // Determine whether this book spans literary containers (Volume / Part / Book).
    // When containers exist, they print as divider pages at heading level 1..depth,
    // and each chapter prints at its own `ancestor_depth + 1` so uneven nesting stays accurate.
    let max_container_depth = if emit_dividers {
        nodes
            .iter()
            .map(|n| work.ancestor_titles(n.id).len())
            .max()
            .unwrap_or(0)
            .min(2)
    } else {
        0
    };

    let header_body = build_header_snippet(l, header_left, &book.title);
    let footer_body = build_footer_snippet(l);
    let heading_rules = build_heading_rules(l);

    // Explicit `top-edge: 0.72em, bottom-edge: -0.28em` locks Typst's line box height to
    // EXACTLY 1.00em (`font_size_pt`), so `par.leading = leading_pt - font_size_pt` produces
    // true baseline-to-baseline pitch equal to `leading_pt` regardless of font metrics.
    let leading_gap = (l.leading_pt - l.font_size_pt).max(0.0);
    let binding_str = match l.page_direction {
        PageDirection::Ltr => "left",
        PageDirection::Rtl => "right",
    };
    let text_dir_str = match l.text_direction {
        TextDirection::Ltr => "ltr",
        TextDirection::Rtl => "rtl",
    };
    let typst_lang = sanitize_typst_lang(work.effective_language());
    let ext_b_chars = collect_cjk_ext_b_chars(nodes);
    let font_expr = build_font_list_expr(
        l.font_family.trim(),
        work.effective_language(),
        fonts,
        &ext_b_chars,
    );

    let _ = writeln!(
        out,
        r#"#set document(title: "{title}")
// Helper: returns true strictly on empty verso pages inserted by `#pagebreak(to: "odd")`.
#let quire-is-blank-page() = {{
  let prev = query(selector(<quire-bg>).before(here()))
  let next = query(selector(<quire-bg>).after(here()))
  (
    prev.len() > 0
    and prev.last().value == "start"
    and prev.last().location().page() < here().page()
    and next.len() > 0
    and next.first().location().page() > here().page()
  )
}}

#let quire-is-toc-page() = {{
  let starts = query(selector(<quire-toc-start>).before(here()))
  let ends = query(selector(<quire-toc-end>).after(here()))
  (
    starts.len() > 0
    and ends.len() > 0
    and starts.last().location().page() <= here().page()
    and ends.first().location().page() >= here().page()
  )
}}

#let quire-is-plate-page() = {{
  let plates = query(selector(<quire-plate>))
  plates.any(el => el.location().page() == here().page())
}}

#let quire-is-divider-page() = {{
  let divs = query(selector(<quire-divider-page>))
  divs.any(el => el.location().page() == here().page())
}}

#let quire-is-chapter-open-page() = {{
  let starts = query(selector(<quire-chapter-top>))
  starts.any(el => el.location().page() == here().page())
}}

#set page(
  width: {w}mm,
  height: {h}mm,
  binding: {binding},
  margin: (inside: {mi}mm, outside: {mo}mm, top: {mt}mm, bottom: {mb}mm),
  header-ascent: 28%,
  footer-descent: 32%,
  header: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() or quire-is-plate-page() or quire-is-divider-page() or quire-is-toc-page() or quire-is-chapter-open-page() {{ return }}
    {header_body}
  }},
  footer: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() or quire-is-plate-page() or quire-is-divider-page() {{ return }}
    {footer_body}
  }},
)
#set text(
  font: {font_expr},
  size: {size}pt,
  dir: {text_dir},
  top-edge: 0.72em,
  bottom-edge: -0.28em,
  lang: "{lang}",
  hyphenate: {hyphenate},
  costs: (widow: {cost_pct}, orphan: {cost_pct}),
)
#set par(
  justify: {justify},
  leading: {leading_gap:.3}pt,
  spacing: {leading_gap:.3}pt,
  first-line-indent: (amount: {indent}em, all: true),
)
{heading_rules}

// Lightweight horizontal ruby (furigana) helper with zero context/layout passes.
#let quire-ruby(base, rt) = box(baseline: 0.28em)[
  #set text(hyphenate: false)
  #stack(
    dir: ttb,
    spacing: 0.05em,
    align(center)[#text(size: 0.46em, top-edge: "ascender", bottom-edge: "baseline")[#rt]],
    align(center)[#base],
  )
]

// Pure-Typst drop-cap wrapper preserving inline styling, exact line-height alignment, and next-paragraph indent.
#let quire-dropcap(cap, lines: 3, gap: 2mm, tokens) = layout(avail => {{
  let cap-h = {leading}pt * (lines - 1) + {size}pt * 0.72
  let cap-box = box(height: cap-h, cap)
  let cap-w = measure(cap-box).width
  let narrow-w = calc.max(12pt, avail.width - cap-w - gap)
  let wrapped = ()
  let idx = 0
  for _ in range(lines) {{
    if idx >= tokens.len() {{ break }}
    let cur-plain = tokens.at(idx).at(0)
    let cur-content = tokens.at(idx).at(1)
    idx += 1
    while idx < tokens.len() {{
      let cand-plain = cur-plain + " " + tokens.at(idx).at(0)
      if measure(cand-plain).width <= narrow-w {{
        cur-plain = cand-plain
        cur-content = [#cur-content #tokens.at(idx).at(1)]
        idx += 1
      }} else {{
        break
      }}
    }}
    wrapped.push(cur-content)
  }}
  let has-rest = idx < tokens.len()
  block(above: 0pt, below: if has-rest {{ {leading_gap:.3}pt }} else {{ {leading_gap:.3}pt }})[
    #grid(
      columns: (cap-w, gap, 1fr),
      align: (top + start, top, top + start),
      cap-box,
      [],
      {{
        set par(first-line-indent: 0pt, justify: {justify}, leading: {leading_gap:.3}pt, spacing: 0pt)
        for (i, ln) in wrapped.enumerate() {{
          ln
          if i + 1 < wrapped.len() or has-rest {{
            linebreak(justify: {justify})
          }}
        }}
      }}
    )
  ]
  if has-rest {{
    let rest-items = tokens.slice(idx).map(t => t.at(1))
    par(first-line-indent: 0pt, justify: {justify})[#rest-items.join([ ])]
  }}
}})

// Full-page custom artwork helper (centers image edge-to-edge on trim box without overflowing).
#let quire-full-page-art(path, extra: none) = block(width: 100%, height: 100%, breakable: false)[
  #if extra != none {{ place(top + left)[#extra] }}
  #context {{
    let even = calc.even(here().page())
    let left-m = if {rtl_pages} {{ if even {{ {mi}mm }} else {{ {mo}mm }} }} else {{ if even {{ {mo}mm }} else {{ {mi}mm }} }}
    place(top + left, dx: -left-m, dy: -{mt}mm, box(width: {w}mm, height: {h}mm)[
      #align(center + horizon)[#image(path, width: 100%, height: 100%, fit: "contain")]
    ])
  }}
]
"#,
        title = escape_typst_string(&book.title),
        w = l.trim_width_mm,
        h = l.trim_height_mm,
        binding = binding_str,
        rtl_pages = l.page_direction == PageDirection::Rtl,
        mi = l.margin_inner_mm,
        mo = l.margin_outer_mm,
        mt = l.margin_top_mm,
        mb = l.margin_bottom_mm,
        min_p = min_numbered_page,
        header_body = header_body,
        footer_body = footer_body,
        font_expr = font_expr,
        size = l.font_size_pt,
        text_dir = text_dir_str,
        lang = typst_lang,
        hyphenate = l.hyphenate,
        cost_pct = cost_pct,
        justify = l.justify,
        leading = l.leading_pt,
        leading_gap = leading_gap,
        indent = l.indent_em,
        heading_rules = heading_rules,
    );

    if l.include_title_page {
        if let Some(ref tp_id) = l.title_page_asset
            && let Some(pa) = prepared_assets.get(tp_id)
        {
            let _ = writeln!(
                out,
                "#metadata(true) <quire-plate>\n#metadata((kind: \"title-page\")) <quire-marker>\n#quire-full-page-art(\"{}\")\n",
                escape_typst_string(&pa.vpath),
            );
        } else {
            let _ = writeln!(
                out,
                r#"#metadata((kind: "title-page")) <quire-marker>
#align(center + horizon)[
  #set text(hyphenate: false)
  #set par(justify: false, first-line-indent: 0pt)
  #text(size: 20pt)[{title}]
  {subtitle}
  #v(12mm)
  #text(size: 11pt, style: "italic")[{author}]
]
"#,
                title = escape_typst_markup(&book.title),
                subtitle = book
                    .subtitle
                    .as_deref()
                    .map(|s| format!("#v(4mm)\n  #text(size: 12pt)[{}]", escape_typst_markup(s)))
                    .unwrap_or_default(),
                author = escape_typst_markup(header_left),
            );
        }
    }

    if book.toc.enabled {
        emit_recto_break(&mut out);
        out.push_str("#metadata(true) <quire-toc-start>\n");
        out.push_str("#metadata(true) <quire-chapter-top>\n");
        emit_toc(&mut out, &book.toc, max_container_depth > 0);
        out.push_str("#metadata(true) <quire-toc-end>\n");
    }

    let mut active_ancestors: Vec<(NodeId, String)> = Vec::new();
    let mut emitted_any_body = l.include_title_page || book.toc.enabled;

    for (idx, node) in nodes.iter().enumerate() {
        let ancestors: Vec<(NodeId, String)> = if emit_dividers {
            work.ancestor_containers(node.id)
                .into_iter()
                .take(max_container_depth)
                .collect()
        } else {
            Vec::new()
        };

        // Emit half-title divider pages whenever we enter a new literary Volume / Part / Book.
        let mut common = 0usize;
        while common < active_ancestors.len()
            && common < ancestors.len()
            && active_ancestors[common].0 == ancestors[common].0
        {
            common += 1;
        }
        let mut just_emitted_divider = false;
        // A container continued from an earlier physical book gets no second divider page, only
        // an invisible outline entry so the TOC keeps its Volume > Chapter nesting. The entry
        // goes onto the next page this loop opens, so its TOC page number is not the TOC's own.
        let mut continued_headings = String::new();
        for (lvl_idx, (anc_id, title)) in ancestors.iter().enumerate().skip(common) {
            if continued_containers.contains(anc_id) {
                let _ = writeln!(
                    continued_headings,
                    "#place(hide[#heading(level: {}, outlined: true)[{}] <quire-part-heading-hidden>])",
                    lvl_idx + 1,
                    escape_typst_markup(title),
                );
                continue;
            }
            emit_divider_page(
                &mut out,
                *anc_id,
                title,
                lvl_idx + 1,
                emitted_any_body,
                l,
                prepared_assets,
                &std::mem::take(&mut continued_headings),
            );
            emitted_any_body = true;
            just_emitted_divider = true;
        }
        let node_chapter_level = if emit_dividers {
            (ancestors.len() + 1).min(3)
        } else {
            1
        };
        active_ancestors = ancestors;

        emit_chapter(
            &mut out,
            node,
            node_chapter_level,
            emitted_any_body,
            idx > 0 && !just_emitted_divider,
            l,
            prepared_assets,
            image_overrides,
            &continued_headings,
        );
        emitted_any_body = true;
    }

    if emit_dividers && l.include_end_page {
        emit_end_page(&mut out, book, emitted_any_body, prepared_assets);
    }

    out
}

fn resolve_end_page_lines(book: &PhysicalBook) -> (String, Option<String>) {
    let custom_title = book
        .layout
        .end_page_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let custom_sub = book
        .layout
        .end_page_subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    if let Some(t) = custom_title {
        (t, custom_sub)
    } else if let Some(sub) = book
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (
            format!("End of {sub}"),
            custom_sub.or_else(|| Some(book.title.clone())),
        )
    } else {
        (format!("End of {}", book.title), custom_sub)
    }
}

/// `page_prelude` is out-of-flow markup placed on the divider page (outline entries of
/// containers continued from an earlier physical book).
#[allow(clippy::too_many_arguments)]
fn emit_divider_page(
    out: &mut String,
    node_id: NodeId,
    title: &str,
    heading_lvl: usize,
    after_preceding_content: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    page_prelude: &str,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    out.push_str("#metadata(true) <quire-divider-page>\n");
    out.push_str("#metadata(true) <quire-chapter-top>\n");
    out.push_str(page_prelude);
    let _ = writeln!(
        out,
        "#metadata((kind: \"divider-page\", id: {}, title: \"{}\")) <quire-marker>",
        node_id.0,
        escape_typst_string(title),
    );
    if let Some(aid) = layout.divider_page_assets.get(&node_id)
        && let Some(pa) = prepared_assets.get(aid)
    {
        let _ = writeln!(
            out,
            "#quire-full-page-art(\"{}\", extra: hide[#heading(level: {heading_lvl}, outlined: true)[{}] <quire-part-heading-hidden>])\n",
            escape_typst_string(&pa.vpath),
            escape_typst_markup(title),
        );
    } else {
        let _ = writeln!(
            out,
            "#heading(level: {heading_lvl})[{}] <quire-part-heading>\n",
            escape_typst_markup(title)
        );
    }
}

fn emit_end_page(
    out: &mut String,
    book: &PhysicalBook,
    after_preceding_content: bool,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    let (end_title, end_sub) = resolve_end_page_lines(book);
    out.push_str("#metadata(true) <quire-divider-page>\n");
    out.push_str("#metadata(true) <quire-chapter-top>\n");
    let _ = writeln!(
        out,
        "#metadata((kind: \"end-page\", title: \"{}\")) <quire-marker>",
        escape_typst_string(&end_title),
    );
    if let Some(ref aid) = book.layout.end_page_asset
        && let Some(pa) = prepared_assets.get(aid)
    {
        let _ = writeln!(
            out,
            "#quire-full-page-art(\"{}\")\n",
            escape_typst_string(&pa.vpath),
        );
    } else {
        let sub_markup = end_sub
            .as_deref()
            .map(|s| format!("#v(4mm)\n    #text(size: 11pt)[{}]", escape_typst_markup(s)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            r#"#block(width: 100%, height: 100%, breakable: false)[
  #align(center + horizon)[
    #set text(hyphenate: false)
    #set par(justify: false, first-line-indent: 0pt)
    #text(size: 16pt, style: "italic", tracking: 0.04em)[{title}]
    {sub_markup}
    #v(5mm)
    #line(length: 28mm, stroke: 0.45pt)
  ]
]
"#,
            title = escape_typst_markup(&end_title),
        );
    }
}

fn emit_recto_break(out: &mut String) {
    out.push_str("#metadata(\"start\") <quire-bg>\n");
    out.push_str("#pagebreak(to: \"odd\", weak: true)\n");
    out.push_str("#metadata(\"end\") <quire-bg>\n");
}

fn emit_toc(out: &mut String, toc: &crate::model::TocConfig, has_containers: bool) {
    let title = escape_typst_markup(&toc.title);
    let depth = toc.depth.clamp(1, 3);
    let bold_l1 = if has_containers && depth >= 2 {
        "  #show outline.entry.where(level: 1): set text(weight: \"bold\")\n"
    } else {
        ""
    };
    match toc.style {
        TocStyle::Classic => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Clean => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), it.body() + h(1fr) + it.page()))\n  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Compact => {
            let _ = writeln!(
                out,
                "#[\n  #set text(size: 8.8pt)\n  #set par(first-line-indent: 0pt, justify: false, leading: 2.2pt, spacing: 2.4pt)\n{bold_l1}  #outline(title: [{title}], depth: {depth}, indent: 0.9em)\n]\n"
            );
        }
    }
}

fn sanitize_typst_lang(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "en".to_string();
    };
    let primary = primary_lang_subtag(raw);
    let mapped = match primary.as_str() {
        "eng" => "en",
        "ara" => "ar",
        "heb" | "iw" => "he",
        "jpn" => "ja",
        "zho" | "chi" => "zh",
        "kor" => "ko",
        "pol" => "pl",
        "ell" | "gre" => "el",
        "ben" => "bn",
        "tha" => "th",
        "fra" | "fre" => "fr",
        "deu" | "ger" => "de",
        "spa" => "es",
        "por" => "pt",
        "ita" => "it",
        "rus" => "ru",
        "fas" | "per" => "fa",
        "urd" => "ur",
        "yid" | "ji" => "yi",
        "in" => "id",
        other => other,
    };
    if !mapped.is_empty() && mapped.parse::<typst::text::Lang>().is_ok() {
        mapped.to_string()
    } else {
        "en".to_string()
    }
}

fn build_font_list_expr(
    primary: &str,
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    let mut families: Vec<String> = Vec::new();
    let trimmed = primary.trim();
    if !trimmed.is_empty() {
        families.push(trimmed.to_string());
    }

    if let Some(reg) = fonts {
        let push_if_loaded = |families: &mut Vec<String>, cand: &str| -> bool {
            if reg.has_family(cand) && !families.iter().any(|f| f.eq_ignore_ascii_case(cand)) {
                families.push(cand.to_string());
                true
            } else {
                false
            }
        };
        let lang_raw = effective_lang.unwrap_or("").to_ascii_lowercase();
        let primary_lang = primary_lang_subtag(&lang_raw);
        let script_fallback: Option<(char, &[&str])> = match primary_lang.as_str() {
            "ar" | "ara" | "fa" | "fas" | "per" | "ur" | "urd" => Some((
                'ب',
                &[
                    "Noto Naskh Arabic",
                    "Noto Kufi Arabic",
                    "Noto Sans Arabic",
                    "Geeza Pro",
                ],
            )),
            "he" | "heb" | "iw" | "yi" | "yid" => Some((
                'ש',
                &["Noto Serif Hebrew", "Noto Sans Hebrew", "New Peninim MT"],
            )),
            "bn" | "ben" => Some((
                'ক',
                &["Noto Serif Bengali", "Noto Sans Bengali", "Kohinoor Bangla"],
            )),
            "th" | "tha" => Some((
                'ก',
                &[
                    "Noto Serif Thai",
                    "Noto Looped Thai",
                    "Noto Sans Thai",
                    "Thonburi",
                ],
            )),
            "ja" | "jpn" => Some((
                'あ',
                &[
                    "Noto Serif CJK JP",
                    "Noto Sans CJK JP",
                    "Hiragino Mincho ProN",
                ],
            )),
            "zh" | "zho" | "chi" => {
                let hong_kong = lang_raw.contains("-hk") || lang_raw.contains("_hk");
                let traditional = hong_kong
                    || lang_raw.contains("hant")
                    || lang_raw.contains("-tw")
                    || lang_raw.contains("_tw");
                if hong_kong {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK HK",
                            "Noto Serif CJK TC",
                            "Noto Serif CJK SC",
                            "Noto Sans CJK HK",
                            "Noto Sans CJK TC",
                            "Noto Sans CJK SC",
                        ],
                    ))
                } else if traditional {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK TC",
                            "Noto Serif CJK SC",
                            "Noto Sans CJK TC",
                            "Noto Sans CJK SC",
                        ],
                    ))
                } else {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK SC",
                            "Noto Serif CJK TC",
                            "Noto Sans CJK SC",
                            "Noto Sans CJK TC",
                        ],
                    ))
                }
            }
            "ko" | "kor" => Some((
                '한',
                &[
                    "Noto Serif CJK KR",
                    "Noto Sans CJK KR",
                    "Apple SD Gothic Neo",
                ],
            )),
            "hi" | "mr" | "sa" | "ne" => Some(('क', &["Noto Serif Devanagari"])),
            _ => None,
        };
        // Only append a same-script fallback when the requested primary family does NOT
        // already cover that script, and stop after the first matching fallback family so
        // competing variants (e.g. Looped/Sans Thai) never override an explicit Serif choice.
        if let Some((sample_ch, candidates)) = script_fallback
            && (trimmed.is_empty() || !reg.family_has_glyph(trimmed, sample_ch))
        {
            for &cand in candidates {
                if push_if_loaded(&mut families, cand) {
                    break;
                }
            }
        }

        // CJK Extension B (SIP Plane 2, U+20000..=U+2FA1F) fallback:
        // Standard Noto Serif/Sans CJK faces cover BMP + only a handful of Jōyō Ext-B glyphs.
        // Append ONE loaded Ext-B family when either the document is CJK and the current stack
        // lacks broad Ext-B coverage, or the document contains actual Plane-2 characters missing
        // from the current stack (including non-CJK scholarly works quoting rare kanji/hanzi).
        let is_cjk_lang = matches!(
            primary_lang.as_str(),
            "ja" | "jpn" | "zh" | "zho" | "chi" | "ko" | "kor"
        );
        let missing_ext_b: Vec<char> = ext_b_chars
            .iter()
            .copied()
            .filter(|&ch| !families.iter().any(|f| reg.family_has_glyph(f, ch)))
            .collect();
        let need_broad_ext_b =
            is_cjk_lang && !families.iter().any(|f| reg.family_covers_cjk_ext_b(f));
        if !missing_ext_b.is_empty() || need_broad_ext_b {
            const EXT_B_CANDIDATES: &[&str] = &[
                "HanaMinB",
                "Hanazono Mincho B",
                "Plangothic P2",
                "BabelStone Han",
                "TW-Sung-Ext-B",
                "SimSun-ExtB",
                "MingLiU-ExtB",
                "PMingLiU-ExtB",
                "IPAmjMincho",
                "Jigmo2",
                "TH-Tshyn-P2",
                "TW-Kai-Ext-B",
            ];
            let mut added_ext_b = false;
            for &cand in EXT_B_CANDIDATES {
                let covers_need = if !missing_ext_b.is_empty() {
                    missing_ext_b
                        .iter()
                        .any(|&ch| reg.family_has_glyph(cand, ch))
                } else {
                    reg.family_covers_cjk_ext_b(cand)
                };
                if covers_need && push_if_loaded(&mut families, cand) {
                    added_ext_b = true;
                    break;
                }
            }
            if !added_ext_b {
                let dynamic = if !missing_ext_b.is_empty() {
                    reg.find_family_for_chars(&missing_ext_b, false, &families)
                } else {
                    reg.find_family_for_chars(&CJK_EXT_B_SAMPLES, true, &families)
                };
                if let Some(fam) = dynamic {
                    families.push(fam);
                }
            }
        }

        push_if_loaded(&mut families, "DejaVu Serif");
    }

    if families.len() <= 1 {
        let sole = families.first().map(String::as_str).unwrap_or(trimmed);
        format!("\"{}\"", escape_typst_string(sole))
    } else {
        let joined: Vec<String> = families
            .iter()
            .map(|f| format!("\"{}\"", escape_typst_string(f)))
            .collect();
        format!("({})", joined.join(", "))
    }
}

fn build_header_snippet(l: &LayoutSpec, header_left: &str, book_title: &str) -> String {
    let left_txt = escape_typst_markup(header_left);
    let right_txt = escape_typst_markup(book_title);
    let rtl_pages = l.page_direction == PageDirection::Rtl;
    let rtl_text = l.text_direction == TextDirection::Rtl;

    // Physical outer alignment:
    // - Left-bound (`ltr`): even pages have outer = left, odd pages have outer = right.
    // - Right-bound (`rtl`): even pages have outer = right, odd pages have outer = left.
    let (even_outer, odd_outer) = if rtl_pages {
        ("right", "left")
    } else {
        ("left", "right")
    };
    let (even_inner, odd_inner) = if rtl_pages {
        ("left", "right")
    } else {
        ("right", "left")
    };

    match (l.running_headers, l.folio_position) {
        (false, FolioPosition::TopOuter) => format!(
            "set text(size: 8.5pt)\n    if calc.even(p) {{ align({even_outer})[#p] }} else {{ align({odd_outer})[#p] }}"
        ),
        (false, _) => String::new(),
        (true, FolioPosition::TopOuter) => {
            // In Typst, `grid` places column 0 on the start edge (left in LTR text, right in RTL text).
            let even_folio_first = (even_outer == "left") != rtl_text;
            let odd_folio_first = (odd_outer == "left") != rtl_text;
            let even_row = if even_folio_first {
                format!("grid(columns: (auto, 1fr), [#p], align({even_inner})[#emph[{left_txt}]])")
            } else {
                format!("grid(columns: (1fr, auto), align({even_inner})[#emph[{left_txt}]], [#p])")
            };
            let odd_row = if odd_folio_first {
                format!("grid(columns: (auto, 1fr), [#p], align({odd_inner})[#emph[#title]])")
            } else {
                format!("grid(columns: (1fr, auto), align({odd_inner})[#emph[#title]], [#p])")
            };
            format!(
                r#"set text(size: 8pt)
    if calc.even(p) {{
      {even_row}
    }} else {{
      let ch = query(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)).before(here()))
      let title = if ch.len() > 0 {{ ch.last().body }} else {{ [{right_txt}] }}
      {odd_row}
    }}"#
            )
        }
        (true, _) => format!(
            r#"set text(size: 8pt, style: "italic")
    if calc.even(p) {{
      align({even_outer})[{left_txt}]
    }} else {{
      let ch = query(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)).before(here()))
      if ch.len() > 0 {{ align({odd_outer})[#ch.last().body] }} else {{ align({odd_outer})[{right_txt}] }}
    }}"#
        ),
    }
}

fn build_footer_snippet(l: &LayoutSpec) -> String {
    let (even_outer, odd_outer) = if l.page_direction == PageDirection::Rtl {
        ("right", "left")
    } else {
        ("left", "right")
    };
    match l.folio_position {
        FolioPosition::BottomCenter => {
            "set text(size: 8.5pt)\n    align(center)[#p]".to_string()
        }
        FolioPosition::BottomOuter => format!(
            "set text(size: 8.5pt)\n    if calc.even(p) {{ align({even_outer})[#p] }} else {{ align({odd_outer})[#p] }}"
        ),
        FolioPosition::TopOuter => {
            "if not quire-is-chapter-open-page() { return }\n    set text(size: 8.5pt)\n    align(center)[#p]"
                .to_string()
        }
    }
}

fn build_heading_rules(l: &LayoutSpec) -> String {
    // Disambiguate Part/Volume/Book divider pages (`<quire-part-heading>`) from fresh-page
    // chapter headings (`<quire-chapter-heading>`) and mid-page same_page continuation headings
    // (`<quire-chapter-heading-flow>`). Folding `chapter_top_space_mm` into the fresh-page heading
    // block's top inset with `sticky: false` prevents a tall unbreakable opening illustration from
    // pushing the chapter heading off its odd recto page while leaving a blank `#v(...)` behind.
    let top_sink = l.chapter_top_space_mm.max(0.0);
    let chapter_inner = |is_flow: bool| -> String {
        let sticky = if is_flow { "true" } else { "false" };
        let inset_part = if !is_flow && top_sink > 0.01 {
            format!(", inset: (top: {top_sink:.2}mm)")
        } else {
            String::new()
        };
        match l.chapter_heading_style {
            ChapterHeadingStyle::Centered => format!(
                r#"block(above: 0pt, below: 8mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(center)[#text(size: 15pt, weight: "regular", tracking: 0.04em)[#it.body]]
    ]"#
            ),
            ChapterHeadingStyle::Left => format!(
                r#"block(above: 0pt, below: 7mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(start)[#text(size: 15pt, weight: "semibold", tracking: 0.02em)[#it.body]]
    ]"#
            ),
            ChapterHeadingStyle::Ornamental => format!(
                r#"block(above: 0pt, below: 8mm, width: 100%, sticky: {sticky}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      #align(center)[
        #text(size: 15pt, weight: "regular", tracking: 0.05em)[#it.body]
        #v(2.5mm)
        #line(length: 28mm, stroke: 0.45pt)
      ]
    ]"#
            ),
        }
    };
    let chapter_fresh = chapter_inner(false);
    let chapter_flow = chapter_inner(true);

    let mut rules = format!(
        r#"#show heading.where(outlined: true): it => {{
  if it.has("label") and it.label == <quire-part-heading-hidden> {{
    box(width: 0pt, height: 0pt)[]
  }} else if it.has("label") and it.label == <quire-part-heading> {{
    let sz = if it.level == 1 {{ 18pt }} else {{ 16pt }}
    block(width: 100%, height: 100%, breakable: false)[
      #align(center + horizon)[
        #set text(hyphenate: false)
        #set par(justify: false, first-line-indent: 0pt)
        #text(size: sz, weight: "regular", tracking: 0.06em)[#it.body]
        #v(4mm)
        #line(length: 34mm, stroke: 0.5pt)
      ]
    ]
  }} else if it.has("label") and it.label == <quire-chapter-heading-flow> {{
    {chapter_flow}
  }} else {{
    {chapter_fresh}
  }}
}}
#show heading.where(level: 1, outlined: false): it => block(above: 0pt, below: 8mm, width: 100%, sticky: true)[
  #set text(hyphenate: false)
  #set par(justify: false, first-line-indent: 0pt)
  #align(center)[#text(size: 15pt, weight: "regular", tracking: 0.04em)[#it.body]]
]
"#
    );

    // In-chapter subheadings (always sticky so headings never strand alone at page bottom).
    for sub in 2..=6 {
        let sz = if sub <= 2 { "11.5pt" } else { "10.5pt" };
        let _ = writeln!(
            rules,
            r#"#show heading.where(level: {sub}, outlined: false): it => block(above: 5mm, below: 2.5mm, width: 100%, sticky: true)[
  #set par(justify: false, first-line-indent: 0pt)
  #text(size: {sz}, weight: "semibold")[#it.body]
]"#
        );
    }

    rules
}

/// `page_prelude` is out-of-flow markup placed where the chapter opens (outline entries of
/// containers continued from an earlier physical book).
#[allow(clippy::too_many_arguments)]
fn emit_chapter(
    out: &mut String,
    node: &LiteraryNode,
    chapter_level: usize,
    after_preceding_content: bool,
    same_page_continuation: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    page_prelude: &str,
) {
    let starts_fresh_page = match layout.chapter_start {
        ChapterStart::Recto => {
            if after_preceding_content {
                emit_recto_break(out);
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
            true
        }
        ChapterStart::NextPage => {
            if after_preceding_content {
                out.push_str("#pagebreak(weak: true)\n");
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
            true
        }
        ChapterStart::SamePage => {
            if after_preceding_content && !same_page_continuation {
                emit_recto_break(out);
                out.push_str("#metadata(true) <quire-chapter-top>\n");
                true
            } else if same_page_continuation {
                let _ = writeln!(
                    out,
                    "#v({:.2}mm, weak: true)",
                    layout.chapter_break_space_mm.max(2.0)
                );
                false
            } else {
                out.push_str("#metadata(true) <quire-chapter-top>\n");
                true
            }
        }
    };

    out.push_str(page_prelude);

    let override_cfg = layout.chapter_overrides.get(&node.id);
    let has_override = override_cfg
        .map(|o| o.leading_delta_pt.abs() > 1e-6 || o.tracking_em.abs() > 1e-6)
        .unwrap_or(false);

    if has_override {
        out.push_str("#[\n");
        if let Some(ov) = override_cfg {
            if ov.leading_delta_pt.abs() > 1e-6 {
                let gap = (layout.leading_pt + ov.leading_delta_pt - layout.font_size_pt).max(0.0);
                let _ = writeln!(out, "#set par(leading: {gap:.3}pt, spacing: {gap:.3}pt)");
            }
            if ov.tracking_em.abs() > 1e-6 {
                let _ = writeln!(out, "#set text(tracking: {:.4}em)", ov.tracking_em);
            }
        }
    }

    let _ = writeln!(
        out,
        "#metadata((kind: \"chapter-start\", id: {})) <quire-marker>",
        node.id.0
    );
    let heading_label = if starts_fresh_page {
        "<quire-chapter-heading>"
    } else {
        "<quire-chapter-heading-flow>"
    };
    let _ = writeln!(
        out,
        "#heading(level: {chapter_level})[{}] {heading_label}\n",
        escape_leading_numbered_list(&escape_typst_markup(&node.title))
    );

    let kwn_set = layout.keep_with_next_blocks.get(&node.id);
    let eff_par_gap = (layout.leading_pt + override_cfg.map_or(0.0, |o| o.leading_delta_pt)
        - layout.font_size_pt)
        .max(0.0);
    let mut drop_cap_applied = false;
    let mut suppress_next_indent = true;
    let mut bi = 0usize;
    while bi < node.blocks.len() {
        let block = &node.blocks[bi];
        let keep_with_next = kwn_set.is_some_and(|s| s.contains(&bi));
        if !drop_cap_applied && let Block::Paragraph(inlines) = block {
            let mut drop_buf = String::new();
            if try_emit_drop_cap_paragraph(
                &mut drop_buf,
                inlines,
                layout,
                override_cfg,
                prepared_assets,
            ) {
                if keep_with_next {
                    let breakable = block.word_count() > 40;
                    let _ = writeln!(
                        out,
                        "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                    );
                    out.push_str(&drop_buf);
                    out.push_str("]\n\n");
                } else {
                    out.push_str(&drop_buf);
                }
                drop_cap_applied = true;
                suppress_next_indent = false;
                bi += 1;
                continue;
            }
            drop_cap_applied = true;
        }

        // Keep an image together with an immediately following short caption paragraph
        // (e.g. "Fig. 32. ...") inside a single unbreakable block—ONLY when the image is
        // visible and has no explicit caption or caption_override, so hiding or editing
        // an image never silently swallows a separate following paragraph block.
        if let Block::Image {
            asset_id,
            alt,
            caption,
        } = block
        {
            let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
            let allow_following_pair = spec.placement != ImagePlacement::Hidden
                && caption.as_deref().is_none_or(|c| c.trim().is_empty())
                && spec
                    .caption_override
                    .as_deref()
                    .is_none_or(|c| c.trim().is_empty());
            let following_caption = if allow_following_pair {
                node.blocks.get(bi + 1).and_then(|next| {
                    if let Block::Paragraph(inlines) = next {
                        let plain = next.plain_text();
                        if is_short_figure_caption(&plain) {
                            return Some(inlines.as_slice());
                        }
                    }
                    None
                })
            } else {
                None
            };
            let consumed_caption = following_caption.is_some();
            // A consumed caption prints inside the image block, so a keep-with-next flag set on
            // the caption paragraph belongs to that block too.
            let sticky = keep_with_next
                || (consumed_caption && kwn_set.is_some_and(|s| s.contains(&(bi + 1))));
            emit_image_block(
                out,
                asset_id,
                alt,
                caption.as_deref(),
                following_caption,
                &spec,
                layout,
                prepared_assets,
                sticky,
            );
            suppress_next_indent = false;
            bi += if consumed_caption { 2 } else { 1 };
            continue;
        }

        match block {
            Block::Paragraph(inlines) => {
                if keep_with_next {
                    let breakable = block.word_count() > 40;
                    let _ = writeln!(
                        out,
                        "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                    );
                    emit_paragraph(out, inlines, suppress_next_indent);
                    out.push_str("]\n\n");
                } else {
                    emit_paragraph(out, inlines, suppress_next_indent);
                }
                suppress_next_indent = false;
            }
            Block::Heading { level, content } => {
                let sub_lvl =
                    (chapter_level + usize::from((*level).saturating_sub(1).max(1))).min(5);
                let mut h_rendered = String::new();
                emit_inlines(&mut h_rendered, content);
                let safe_h = escape_leading_numbered_list(&h_rendered);
                let _ = writeln!(
                    out,
                    "#heading(level: {sub_lvl}, outlined: false)[{safe_h}]\n"
                );
                suppress_next_indent = true;
            }
            Block::SceneBreak => {
                emit_scene_break(out, layout, prepared_assets, keep_with_next);
                suppress_next_indent = true;
            }
            _ => {
                emit_block(
                    out,
                    block,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                );
                suppress_next_indent = false;
            }
        }
        bi += 1;
    }

    let _ = writeln!(
        out,
        "#metadata((kind: \"chapter-end\", id: {})) <quire-marker>\n",
        node.id.0
    );

    if has_override {
        out.push_str("]\n");
    }
}

pub(crate) fn is_short_figure_caption(plain: &str) -> bool {
    let trimmed = plain.trim();
    if trimmed.is_empty() || trimmed.split_whitespace().count() > 35 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("fig.")
        || low.starts_with("fig ")
        || low.starts_with("figure ")
        || low.starts_with("plate ")
        || low.starts_with("diagram ")
        || low.starts_with("illus.")
}

fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    override_cfg: Option<&crate::model::ChapterOverride>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) -> bool {
    let cap_cfg: Option<(String, u8, f64)> =
        if let Some(asset_id) = override_cfg.and_then(|o| o.drop_cap_asset.as_ref()) {
            prepared_assets.get(asset_id).map(|pa| {
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    3,
                    2.0,
                )
            })
        } else {
            None
        };

    let Some((initial_letter, tokens)) = extract_drop_cap_tokens(inlines) else {
        return false;
    };
    // Never break a cursive-joining initial letter (e.g. Arabic/Syriac) away from its word.
    if is_cursive_joining_char(initial_letter) || tokens.len() < 5 {
        return false;
    }

    let (cap_expr, lines, gap_mm) = if let Some(cfg) = cap_cfg {
        cfg
    } else {
        match &layout.drop_cap {
            DropCapStyle::None => return false,
            DropCapStyle::Typographic {
                font_family,
                lines,
                gap_mm,
            } => {
                let font = font_family.as_deref().unwrap_or(&layout.font_family);
                let lines = (*lines).clamp(2, 5);
                let cap_h = layout.leading_pt * f64::from(lines - 1) + layout.font_size_pt * 0.72;
                let cap_size = cap_h / 0.70;
                (
                    format!(
                        "text(font: \"{}\", size: {:.2}pt, top-edge: \"cap-height\", bottom-edge: \"baseline\")[{}]",
                        escape_typst_string(font),
                        cap_size,
                        escape_typst_markup(&initial_letter.to_string())
                    ),
                    lines,
                    *gap_mm,
                )
            }
            DropCapStyle::WoodcutImages {
                assets_by_letter,
                lines,
                gap_mm,
            } => {
                let Some(asset_id) = assets_by_letter.get(&initial_letter) else {
                    return false;
                };
                let Some(pa) = prepared_assets.get(asset_id) else {
                    return false;
                };
                (
                    format!(
                        "image(\"{}\", height: 100%)",
                        escape_typst_string(&pa.vpath)
                    ),
                    (*lines).clamp(2, 5),
                    *gap_mm,
                )
            }
        }
    };

    // Scale drop-cap lines down gently on very short opening paragraphs so they wrap cleanly.
    let eff_lines = if tokens.len() < 12 {
        lines.min(2)
    } else {
        lines
    };

    let _ = write!(
        out,
        "#quire-dropcap({cap_expr}, lines: {eff_lines}, gap: {gap_mm:.2}mm, ("
    );
    for (plain_tok, markup_tok) in &tokens {
        let _ = write!(
            out,
            "(\"{}\", [{}]), ",
            escape_typst_string(plain_tok),
            markup_tok
        );
    }
    out.push_str("))\n\n");
    true
}

/// Extracts the leading alphabetic drop-cap letter and preserves inline emphasis/strong
/// formatting across every remaining word token as `(plain_for_measure, typst_markup)`.
fn extract_drop_cap_tokens(inlines: &[Inline]) -> Option<(char, Vec<(String, String)>)> {
    let mut initial: Option<char> = None;
    let mut tokens: Vec<(String, String)> = Vec::new();
    let mut cur_plain = String::new();
    let mut cur_markup = String::new();

    fn flush(cur_plain: &mut String, cur_markup: &mut String, tokens: &mut Vec<(String, String)>) {
        if !cur_plain.is_empty() {
            tokens.push((std::mem::take(cur_plain), std::mem::take(cur_markup)));
        }
    }

    fn walk(
        inlines: &[Inline],
        em: bool,
        strong: bool,
        initial: &mut Option<char>,
        cur_plain: &mut String,
        cur_markup: &mut String,
        tokens: &mut Vec<(String, String)>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(s) => {
                    let mut chars = s.chars().peekable();
                    if initial.is_none() {
                        while chars.peek().is_some_and(|c| c.is_whitespace()) {
                            chars.next();
                        }
                        if let Some(first) = chars.next() {
                            if first.is_alphabetic() {
                                *initial = Some(first.to_ascii_uppercase());
                                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                                    chars.next();
                                }
                            } else {
                                return;
                            }
                        }
                    }
                    let mut seg = String::new();
                    let push_seg =
                        |seg: &mut String, cur_plain: &mut String, cur_markup: &mut String| {
                            if seg.is_empty() {
                                return;
                            }
                            cur_plain.push_str(seg);
                            let esc = escape_typst_markup(seg);
                            match (em, strong) {
                                (true, true) => {
                                    cur_markup.push_str("#strong[#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push_str("]]");
                                }
                                (true, false) => {
                                    cur_markup.push_str("#emph[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, true) => {
                                    cur_markup.push_str("#strong[");
                                    cur_markup.push_str(&esc);
                                    cur_markup.push(']');
                                }
                                (false, false) => cur_markup.push_str(&esc),
                            }
                            seg.clear();
                        };

                    for ch in chars {
                        if ch.is_whitespace() {
                            push_seg(&mut seg, cur_plain, cur_markup);
                            flush(cur_plain, cur_markup, tokens);
                        } else {
                            seg.push(ch);
                        }
                    }
                    push_seg(&mut seg, cur_plain, cur_markup);
                }
                Inline::Superscript(s) => {
                    cur_plain.push_str(s);
                    cur_markup.push_str("#super[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Subscript(s) => {
                    cur_plain.push_str(s);
                    cur_markup.push_str("#sub[");
                    cur_markup.push_str(&escape_typst_markup(s));
                    cur_markup.push(']');
                }
                Inline::Ruby { base, annotation } => {
                    cur_plain.push_str(base);
                    cur_markup.push_str("#quire-ruby[");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(base));
                    cur_markup.push_str("][");
                    cur_markup.push_str(&escape_typst_markup_no_wrap(annotation));
                    cur_markup.push(']');
                }
                Inline::Footnote(children) => {
                    let mut fn_buf = String::new();
                    emit_inlines(&mut fn_buf, children);
                    cur_markup.push_str("#footnote[");
                    cur_markup.push_str(&fn_buf);
                    cur_markup.push(']');
                }
                Inline::Emphasis(children) => {
                    walk(
                        children, true, strong, initial, cur_plain, cur_markup, tokens,
                    );
                }
                Inline::Strong(children) => {
                    walk(children, em, true, initial, cur_plain, cur_markup, tokens);
                }
                Inline::LineBreak => {
                    flush(cur_plain, cur_markup, tokens);
                }
            }
        }
    }

    walk(
        inlines,
        false,
        false,
        &mut initial,
        &mut cur_plain,
        &mut cur_markup,
        &mut tokens,
    );
    flush(&mut cur_plain, &mut cur_markup, &mut tokens);
    initial.map(|ch| (ch, tokens))
}

fn emit_paragraph(out: &mut String, inlines: &[Inline], suppress_indent: bool) {
    let mut rendered = String::new();
    emit_inlines(&mut rendered, inlines);
    let safe = escape_leading_numbered_list(&rendered);
    if suppress_indent {
        let _ = writeln!(out, "#par(first-line-indent: 0pt)[{safe}]\n");
    } else {
        out.push_str(&safe);
        out.push_str("\n\n");
    }
}

/// Escapes leading `"1984. "` or `"1) "` tokens at the start of a paragraph, heading,
/// or caption so Typst never turns them into numbered lists with hanging indents.
fn escape_leading_numbered_list(rendered: &str) -> String {
    let trimmed = rendered.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0
        && matches!(bytes.get(i), Some(b'.' | b')'))
        && bytes.get(i + 1).is_some_and(u8::is_ascii_whitespace)
    {
        let mut out = String::with_capacity(trimmed.len() + 1);
        out.push_str(&trimmed[..i]);
        out.push('\\');
        out.push(bytes[i] as char);
        out.push_str(&trimmed[i + 1..]);
        out
    } else {
        rendered.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_image_block(
    out: &mut String,
    asset_id: &AssetId,
    alt: &str,
    inline_caption: Option<&str>,
    following_caption_inlines: Option<&[Inline]>,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) {
    if spec.placement == ImagePlacement::Hidden {
        return;
    }
    // Keep-with-next only means something for an image in the text flow: a full-page plate
    // sits between its own page breaks.
    let sticky = sticky && spec.placement == ImagePlacement::Inline;
    let body_w_mm =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(20.0);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(20.0);

    // Explicit `caption_override` replaces both inline caption and any paired caption paragraph,
    // without Typst injecting a conflicting "Figure N:" prefix.
    let caption_markup: Option<String> = if let Some(ov) = spec
        .caption_override
        .as_deref()
        .filter(|c| !c.trim().is_empty())
    {
        Some(escape_leading_numbered_list(&escape_typst_markup(ov)))
    } else if let Some(c) = inline_caption.filter(|c| !c.trim().is_empty()) {
        Some(escape_leading_numbered_list(&escape_typst_markup(c)))
    } else if let Some(inlines) = following_caption_inlines {
        let mut buf = String::new();
        emit_inlines(&mut buf, inlines);
        let safe = escape_leading_numbered_list(&buf);
        (!safe.trim().is_empty()).then_some(safe)
    } else {
        None
    };

    if let Some(pa) = prepared_assets.get(asset_id) {
        match spec.placement {
            ImagePlacement::Inline => {
                let (target_w_mm, target_h_mm) = effective_inline_box_mm(
                    pa.width_px,
                    pa.height_px,
                    body_w_mm,
                    body_h_mm,
                    spec,
                    caption_markup.is_some(),
                );
                let h_expr = target_h_mm
                    .map(|h| format!("{h:.2}mm"))
                    .unwrap_or_else(|| "auto".to_string());
                let _ = writeln!(
                    out,
                    "#block(breakable: false, sticky: {sticky}, width: 100%, above: 3mm, below: 3mm)[#align(center)[\n  #box(height: auto)[#image(\"{}\", width: {:.2}mm, height: {h_expr}, fit: \"contain\")]",
                    escape_typst_string(&pa.vpath),
                    target_w_mm
                );
                if let Some(cap) = caption_markup {
                    let _ = writeln!(
                        out,
                        "  #v(1.8mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{cap}]"
                    );
                }
                out.push_str("]]\n\n");
            }
            ImagePlacement::FullPagePlate => {
                out.push_str("#pagebreak(weak: true)\n");
                out.push_str("#metadata(true) <quire-plate>\n");
                let cap_snippet = caption_markup
                    .map(|c| {
                        format!(
                            "\n  #v(2.5mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{c}]"
                        )
                    })
                    .unwrap_or_default();
                let img_h = if cap_snippet.is_empty() { "94%" } else { "86%" };
                let _ = writeln!(
                    out,
                    "#align(center + horizon)[#block(breakable: false)[#image(\"{}\", width: 100%, height: {img_h}, fit: \"contain\"){cap_snippet}]]\n#pagebreak(weak: true)\n",
                    escape_typst_string(&pa.vpath),
                );
            }
            ImagePlacement::Hidden => {}
        }
    } else {
        let label = if !alt.is_empty() {
            format!("[Unreadable or missing image: {} ({})]", asset_id.0, alt)
        } else {
            format!("[Unreadable or missing image: {}]", asset_id.0)
        };
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, above: 2.5mm, below: 2.5mm, inset: 2.5mm, stroke: 0.4pt + luma(160))[#align(center)[#text(size: 8.5pt, style: \"italic\")[{}]]]\n",
            escape_typst_markup(&label)
        );
    }
}

fn emit_block(
    out: &mut String,
    block: &Block,
    chapter_level: usize,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) {
    match block {
        Block::Paragraph(inlines) => {
            emit_paragraph(out, inlines, false);
        }
        Block::Heading { level, content } => {
            let sub_lvl = (chapter_level + usize::from((*level).saturating_sub(1).max(1))).min(5);
            let mut h_rendered = String::new();
            emit_inlines(&mut h_rendered, content);
            let safe_h = escape_leading_numbered_list(&h_rendered);
            let _ = writeln!(
                out,
                "#heading(level: {sub_lvl}, outlined: false)[{safe_h}]\n"
            );
        }
        Block::SceneBreak => {
            emit_scene_break(out, layout, prepared_assets, false);
        }
        Block::BlockQuote(blocks) => {
            if layout.text_direction == TextDirection::Rtl {
                out.push_str("#pad(right: 8mm, left: 4mm)[\n");
            } else {
                out.push_str("#pad(left: 8mm, right: 4mm)[\n");
            }
            for b in blocks {
                emit_block(
                    out,
                    b,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                );
            }
            out.push_str("]\n\n");
        }
        Block::List { ordered, items } => {
            if !items.is_empty() {
                let fn_name = if *ordered { "enum" } else { "list" };
                let _ = writeln!(
                    out,
                    "#block(above: 2mm, below: 2mm)[#set par(first-line-indent: 0pt)\n#{fn_name}("
                );
                for item in items {
                    out.push_str("  [");
                    emit_inlines(out, item);
                    out.push_str("],\n");
                }
                out.push_str(")]\n\n");
            }
        }
        Block::Table { headers, rows } => {
            let cols = headers
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let _ = writeln!(
                out,
                "#block(breakable: true, above: 3mm, below: 3mm)[#set text(size: 8.8pt)\n#set par(first-line-indent: 0pt, justify: false)\n#table(columns: {cols}, stroke: (x: none, y: 0.35pt), inset: (x: 4pt, y: 3pt),"
            );
            if !headers.is_empty() {
                out.push_str("  table.header(");
                for ci in 0..cols {
                    out.push_str("[#strong[");
                    if let Some(cell) = headers.get(ci) {
                        emit_inlines(out, cell);
                    }
                    out.push_str("]], ");
                }
                out.push_str("),\n");
            }
            for row in rows {
                out.push_str("  ");
                for ci in 0..cols {
                    out.push('[');
                    if let Some(cell) = row.get(ci) {
                        emit_inlines(out, cell);
                    }
                    out.push_str("], ");
                }
                out.push('\n');
            }
            out.push_str(")]\n\n");
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
            emit_image_block(
                out,
                asset_id,
                alt,
                caption.as_deref(),
                None,
                &spec,
                layout,
                prepared_assets,
                false,
            );
        }
    }
}

fn emit_scene_break(
    out: &mut String,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) {
    // Lock scene-break vertical rhythm to an exact multiple of `leading_pt` so
    // body lines following the break stay aligned to the facing page's baseline grid.
    let lead = layout.leading_pt.max(4.0);
    let gap = (layout.leading_pt - layout.font_size_pt).max(0.0);
    let pad = lead + gap;
    if let Some(orn_id) = &layout.scene_break_asset
        && let Some(pa) = prepared_assets.get(orn_id)
    {
        let height_pt = layout.scene_break_height_mm.clamp(4.0, 35.0) * (72.0 / 25.4);
        let slot_h = (height_pt / lead).ceil().max(1.0) * lead;
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {slot_h:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#align(center + horizon)[#image(\"{}\", width: 100%, height: {height_pt:.2}pt, fit: \"contain\")]]\n",
            escape_typst_string(&pa.vpath),
        );
    } else {
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {lead:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#set par(first-line-indent: 0pt, justify: false)\n#align(center + horizon)[{}]]\n",
            escape_typst_markup(&layout.scene_break_glyph)
        );
    }
}

fn emit_inlines(out: &mut String, inlines: &[Inline]) {
    let mut run_len = 0usize;
    emit_inlines_with_wrap(out, inlines, &mut run_len);
}

/// Emits Typst inline markup while inserting zero-width soft break opportunities (`\u{200B}`)
/// inside overly-long whitespace-free runs (e.g. URLs or adjacent unspaced `<em>` tokens)
/// so text wraps cleanly inside the print column instead of clipping past the trim edge.
fn emit_inlines_with_wrap(out: &mut String, inlines: &[Inline], run_len: &mut usize) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => escape_typst_markup_wrapping(out, s, run_len),
            Inline::Emphasis(children) => {
                if *run_len >= 16 {
                    out.push('\u{200B}');
                    *run_len = 0;
                }
                out.push_str("#emph[");
                emit_inlines_with_wrap(out, children, run_len);
                out.push(']');
            }
            Inline::Strong(children) => {
                if *run_len >= 16 {
                    out.push('\u{200B}');
                    *run_len = 0;
                }
                out.push_str("#strong[");
                emit_inlines_with_wrap(out, children, run_len);
                out.push(']');
            }
            Inline::Superscript(s) => {
                out.push_str("#super[");
                escape_typst_markup_wrapping(out, s, run_len);
                out.push(']');
            }
            Inline::Subscript(s) => {
                out.push_str("#sub[");
                escape_typst_markup_wrapping(out, s, run_len);
                out.push(']');
            }
            Inline::Ruby { base, annotation } => {
                out.push_str("#quire-ruby[");
                out.push_str(&escape_typst_markup_no_wrap(base));
                out.push_str("][");
                out.push_str(&escape_typst_markup_no_wrap(annotation));
                out.push(']');
                *run_len = 0;
            }
            Inline::Footnote(children) => {
                out.push_str("#footnote[");
                let mut fn_run = 0usize;
                emit_inlines_with_wrap(out, children, &mut fn_run);
                out.push(']');
            }
            Inline::LineBreak => {
                out.push_str("\\\n");
                *run_len = 0;
            }
        }
    }
}

/// Returns `true` for scripts with native UAX#14 or dictionary line-breaking in Typst
/// (CJK ideographs/kana, Thai, Lao, Khmer, Myanmar) where injecting `\u{200B}` would
/// disrupt kinsoku rules or split words mid-syllable.
fn is_script_self_breaking(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x2E80..=0x9FFF // CJK Radicals, Symbols, Hiragana, Katakana, Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFE30..=0xFE4F // CJK Compatibility Forms
            | 0xFF00..=0xFFEF // Fullwidth & Halfwidth Forms
            | 0x20000..=0x2FA1F // CJK Extensions
    )
}

fn escape_typst_markup_no_wrap(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut chars = s.chars().peekable();
    let mut prev: Option<char> = None;
    while let Some(ch) = chars.next() {
        let next = chars.peek().copied();
        match ch {
            '\\' | '#' | '[' | ']' | '*' | '_' | '`' | '$' | '<' | '>' | '@' | '~' | '/' | '='
            | '+' | '-' => {
                out.push('\\');
                out.push(ch);
            }
            '"' if prev.is_some_and(is_hebrew_letter) && next.is_some_and(is_hebrew_letter) => {
                out.push_str("\\\"");
            }
            '\'' if prev.is_some_and(is_hebrew_letter) => {
                out.push_str("\\'");
            }
            _ => out.push(ch),
        }
        prev = Some(ch);
    }
    out
}

fn escape_typst_markup_wrapping(out: &mut String, s: &str, run_len: &mut usize) {
    let mut chars = s.chars().peekable();
    let mut prev: Option<char> = None;
    while let Some(ch) = chars.next() {
        let next = chars.peek().copied();
        if ch.is_whitespace() {
            *run_len = 0;
            out.push(ch);
            prev = Some(ch);
            continue;
        }
        match ch {
            '\\' | '#' | '[' | ']' | '*' | '_' | '`' | '$' | '<' | '>' | '@' | '~' | '/' | '='
            | '+' | '-' => {
                out.push('\\');
                out.push(ch);
            }
            '"' if prev.is_some_and(is_hebrew_letter) && next.is_some_and(is_hebrew_letter) => {
                out.push_str("\\\"");
            }
            '\'' if prev.is_some_and(is_hebrew_letter) => {
                out.push_str("\\'");
            }
            _ => out.push(ch),
        }
        prev = Some(ch);
        if is_script_self_breaking(ch) {
            *run_len = 0;
            continue;
        }
        *run_len += 1;
        let is_break_punct = matches!(
            ch,
            '/' | '-' | '_' | '.' | ',' | ';' | ':' | '?' | '&' | '=' | ']' | ')' | '—' | '…'
        );
        if (*run_len >= 24 && is_break_punct) || *run_len >= 36 {
            out.push('\u{200B}');
            *run_len = 0;
        }
    }
}

fn escape_typst_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut run_len = 0usize;
    escape_typst_markup_wrapping(&mut out, s, &mut run_len);
    out
}

fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_fallback_skips_competing_same_script_families_when_primary_covers_script() {
        let mut reg = FontRegistry::new();
        let loaded_serif =
            std::fs::read("/usr/share/fonts/truetype/noto/NotoSerifThai-Regular.ttf")
                .map(|b| reg.add_font_bytes(b))
                .unwrap_or(0);
        let loaded_sans = std::fs::read("/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf")
            .or_else(|_| std::fs::read("/usr/share/fonts/truetype/noto/NotoLoopedThai-Regular.ttf"))
            .map(|b| reg.add_font_bytes(b))
            .unwrap_or(0);
        let loaded_latin =
            std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf")
                .map(|b| reg.add_font_bytes(b))
                .unwrap_or(0);
        if loaded_serif == 0 || loaded_sans == 0 || loaded_latin == 0 {
            return;
        }

        // Primary covers Thai -> competing Sans/Looped Thai fallback must NOT be appended.
        let expr_primary_thai =
            build_font_list_expr("Noto Serif Thai", Some("th"), Some(&reg), &[]);
        assert!(expr_primary_thai.contains("Noto Serif Thai"));
        assert!(
            !expr_primary_thai.contains("Noto Sans Thai")
                && !expr_primary_thai.contains("Noto Looped Thai"),
            "competing same-script fallback should not be appended when primary covers script: {expr_primary_thai}"
        );

        // Primary is Latin (lacks Thai) -> appends ONLY the first preferred Thai fallback, not multiple.
        let expr_latin = build_font_list_expr("Liberation Serif", Some("th"), Some(&reg), &[]);
        assert!(expr_latin.contains("Noto Serif Thai"));
        assert!(
            !expr_latin.contains("Noto Sans Thai") && !expr_latin.contains("Noto Looped Thai"),
            "fallback list should stop after first loaded same-script family: {expr_latin}"
        );
    }

    /// Rewrites a TrueType font's `cmap` table with a valid Format 12 subtable covering ASCII
    /// plus CJK Unified Ideographs Extension B (`U+20000..=U+2A6DF`) so `typst::text::Font`
    /// recognizes real Plane-2 coverage in tests without requiring external system Ext-B fonts.
    fn patch_ttf_with_ext_b_cmap(src: &[u8]) -> Option<Vec<u8>> {
        if src.len() < 12 {
            return None;
        }
        let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
        if src.len() < 12 + num_tables * 16 {
            return None;
        }
        let mut cmap_rec_offset = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if &src[rec..rec + 4] == b"cmap" {
                cmap_rec_offset = Some(rec);
                break;
            }
        }
        let rec = cmap_rec_offset?;

        // Build minimal cmap table: 1 encoding record (Platform 3, Encoding 10 = Windows UCS-4)
        // pointing to a Format 12 subtable with 2 groups: ASCII 0x20..=0x7E and Ext-B 0x20000..=0x2A6DF.
        let mut cmap = Vec::new();
        cmap.extend_from_slice(&0u16.to_be_bytes()); // version
        cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
        cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
        cmap.extend_from_slice(&10u16.to_be_bytes()); // encodingID = Unicode full repertoire
        cmap.extend_from_slice(&12u32.to_be_bytes()); // subtable offset = 12

        // Format 12 header (16 bytes) + 2 SequentialMapGroups (24 bytes) = 40 bytes
        cmap.extend_from_slice(&12u16.to_be_bytes()); // format = 12
        cmap.extend_from_slice(&0u16.to_be_bytes()); // reserved
        cmap.extend_from_slice(&40u32.to_be_bytes()); // length
        cmap.extend_from_slice(&0u32.to_be_bytes()); // language
        cmap.extend_from_slice(&2u32.to_be_bytes()); // numGroups
        // Group 1: ASCII
        cmap.extend_from_slice(&0x0020u32.to_be_bytes());
        cmap.extend_from_slice(&0x007Eu32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());
        // Group 2: CJK Extension B (U+20000..=U+2A6DF)
        cmap.extend_from_slice(&0x20000u32.to_be_bytes());
        cmap.extend_from_slice(&0x2A6DFu32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());

        let mut out = src.to_vec();
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let new_offset = out.len() as u32;
        let new_len = cmap.len() as u32;
        out.extend_from_slice(&cmap);
        out[rec + 8..rec + 12].copy_from_slice(&new_offset.to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&new_len.to_be_bytes());
        Some(out)
    }

    #[test]
    fn cjk_ext_b_fallback_appends_plane2_font_when_primary_lacks_ext_b() {
        let mut reg = FontRegistry::new();
        let Ok(latin_bytes) =
            std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf")
        else {
            return;
        };
        let Ok(dejavu_bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf")
        else {
            return;
        };
        assert!(reg.add_font_bytes(latin_bytes) > 0);
        let ext_b_bytes = patch_ttf_with_ext_b_cmap(&dejavu_bytes).expect("patched cmap");
        assert!(reg.add_font_bytes(ext_b_bytes) > 0);

        let has_noto_cjk = std::fs::read("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc")
            .map(|b| reg.add_font_bytes(b) > 0)
            .unwrap_or(false);

        assert!(!reg.family_covers_cjk_ext_b("Liberation Serif"));
        assert!(reg.family_covers_cjk_ext_b("DejaVu Serif"));

        // Non-CJK book with actual Plane-2 Ext-B glyph ('𠀀') dynamically pulls in the Ext-B family.
        let node = LiteraryNode {
            id: NodeId(1),
            kind: crate::model::NodeKind::Chapter,
            title: "Philology".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text(
                "Rare glyph: \u{20000} and \u{20B9F}.".into(),
            )])],
            children: vec![],
        };
        let found_ext_b = collect_cjk_ext_b_chars(&[&node]);
        assert_eq!(found_ext_b, vec!['\u{20000}', '\u{20B9F}']);

        let en_with_ext_b =
            build_font_list_expr("Liberation Serif", Some("en"), Some(&reg), &found_ext_b);
        assert!(
            en_with_ext_b.contains("DejaVu Serif"),
            "expected Ext-B covering family in fallback tuple: {en_with_ext_b}"
        );

        if has_noto_cjk {
            // Noto Serif CJK covers U+20B9F but NOT full Ext-B (U+20000..U+2A000).
            assert!(
                !reg.family_covers_cjk_ext_b("Noto Serif CJK SC"),
                "BMP Noto Serif CJK must not be mistaken for full Ext-B coverage"
            );
            // zh-HK prefers Noto Serif CJK HK and still appends the Ext-B fallback family.
            let hk_expr = build_font_list_expr("Liberation Serif", Some("zh-HK"), Some(&reg), &[]);
            assert!(
                hk_expr.contains("Noto Serif CJK HK") && hk_expr.contains("DejaVu Serif"),
                "zh-HK stack should prioritize Noto Serif CJK HK + Ext-B fallback: {hk_expr}"
            );
        }
    }

    #[test]
    fn prepare_virtual_assets_respects_filter_and_work_asset_precedence() {
        let mut work_assets = AssetStore::default();
        let mut extra_assets = AssetStore::default();
        let work_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#;
        let extra_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="99" height="99"></svg>"#;

        let shared_id = work_assets.insert("shared-fig", "image/svg+xml", work_svg.to_vec());
        extra_assets.insert("shared-fig", "image/svg+xml", extra_svg.to_vec());
        let unused_corrupt_id =
            work_assets.insert("other-vol-bad", "image/png", b"not-a-valid-png".to_vec());
        let extra_only_id = extra_assets.insert("ornament-1", "image/svg+xml", extra_svg.to_vec());

        let mut filter = HashSet::new();
        filter.insert(shared_id.clone());
        filter.insert(extra_only_id.clone());

        let (vfiles, prepared, bad) =
            prepare_virtual_assets(&work_assets, &extra_assets, &BTreeMap::new(), Some(&filter));

        assert!(
            !bad.contains_key(&unused_corrupt_id),
            "filtered-out assets in other volumes must not be decoded or flagged as bad"
        );
        assert!(prepared.contains_key(&shared_id));
        assert!(prepared.contains_key(&extra_only_id));
        let shared_bytes = &vfiles[&prepared[&shared_id].vpath];
        assert_eq!(
            shared_bytes.as_slice(),
            work_svg,
            "work_assets must take precedence over extra_assets, matching QuireSession::get_asset"
        );
    }
}
