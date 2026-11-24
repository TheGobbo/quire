use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::PageRanges;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;
use typst_svg::SvgOptions;

use crate::diagnostics::{BookDiagnostics, analyze_document};
use crate::images::prepare_image_for_print;
use crate::impose::ImpositionSpec;
use crate::model::{
    AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DropCapStyle, FolioPosition,
    ImagePlacement, ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId, PhysicalBook, TocStyle,
    Work,
};

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TypesetError {
    #[error("no fonts loaded in font registry")]
    NoFonts,
    #[error("typst compile failed: {0}")]
    Compile(String),
    #[error("typst pdf export failed: {0}")]
    PdfExport(String),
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
    pub total_chapter_pages: usize,
    pub rendered_pages: usize,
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
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut book = (*self.book).clone();
        for font in Font::iter(data) {
            book.push(font.info().clone());
            self.fonts.push(font);
            added += 1;
        }
        self.book = LazyHash::new(book);
        added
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
        Datetime::from_ymd(2026, 11, 24)
    }
}

fn project_file_id(path: &str) -> FileId {
    let vpath = VirtualPath::new(path).expect("valid virtual path");
    RootedPath::new(VirtualRoot::Project, vpath).intern()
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
    let markup = generate_typst_source(work, &book, &nodes, &HashMap::new(), &BTreeMap::new());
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
    Ok(document.pages().len())
}

/// Fast single-chapter preview rendered with the exact volume typography settings
/// (margins, font, leading, drop caps, heading style, running headers, image overrides).
/// Compiles only the chosen chapter and exports at most `max_pages` (1..=20) as vector SVG or PDF.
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

    let needed = collect_needed_assets(node, &preview_book.layout);
    let (virtual_files, asset_paths) =
        prepare_virtual_assets(&work.assets, extra_assets, image_overrides, Some(&needed));

    let markup = generate_typst_source(work, &preview_book, &[node], &asset_paths, image_overrides);
    let world = QuireWorld::new(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let warnings: Vec<String> = warned
        .warnings
        .into_iter()
        .map(|w| w.message.to_string())
        .collect();
    let document = warned.output.map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::Compile(joined)
    })?;

    let total_chapter_pages = document.pages().len();
    let limit = max_pages.clamp(1, 20).min(total_chapter_pages.max(1));

    let (svgs, pdf_bytes, rendered_pages) = match format {
        PreviewFormat::Svg => {
            let opts = SvgOptions::default();
            let pages: Vec<String> = document
                .pages()
                .iter()
                .take(limit)
                .map(|page| typst_svg::svg(page, &opts))
                .collect();
            let count = pages.len();
            (pages, None, count)
        }
        PreviewFormat::Pdf => {
            let end = NonZeroUsize::new(limit);
            let pdf_options = PdfOptions {
                ident: Smart::Auto,
                creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
                page_ranges: Some(PageRanges::new(vec![Some(NonZeroUsize::MIN)..=end])),
                tagged: false,
                ..PdfOptions::default()
            };
            let bytes = typst_pdf::pdf(&document, &pdf_options).map_err(|errs| {
                let joined = errs
                    .into_iter()
                    .map(|e| e.message.to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                TypesetError::PdfExport(joined)
            })?;
            (Vec::new(), Some(bytes), total_chapter_pages.min(limit))
        }
    };

    Ok(ChapterPreview {
        node_id: node.id,
        title: node.title.clone(),
        format,
        total_chapter_pages,
        rendered_pages,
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
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }

    let mut titles_by_id: HashMap<NodeId, String> = HashMap::new();
    let mut nodes: Vec<&LiteraryNode> = Vec::with_capacity(book.node_ids.len());
    for &id in &book.node_ids {
        if let Some(node) = work.find_node(id) {
            titles_by_id.insert(id, node.title.clone());
            nodes.push(node);
        }
    }

    let (virtual_files, asset_paths) =
        prepare_virtual_assets(&work.assets, extra_assets, image_overrides, None);

    let markup = generate_typst_source(work, book, &nodes, &asset_paths, image_overrides);
    let world = QuireWorld::new(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);

    let warnings: Vec<String> = warned
        .warnings
        .into_iter()
        .map(|w| w.message.to_string())
        .collect();

    let document = warned.output.map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::Compile(joined)
    })?;

    let diagnostics = analyze_document(
        &document,
        book,
        &nodes,
        &titles_by_id,
        &work.assets,
        image_overrides,
        imposition,
    );

    let pdf_options = PdfOptions {
        ident: Smart::Auto,
        creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
        tagged: false,
        ..PdfOptions::default()
    };
    let pdf_bytes = typst_pdf::pdf(&document, &pdf_options).map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::PdfExport(joined)
    })?;

    let typst_compile_pages = document.pages().len();
    Ok(CompiledBook {
        pdf_bytes,
        diagnostics,
        warnings,
        typst_compile_pages,
    })
}

fn prepare_virtual_assets(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    filter: Option<&HashSet<AssetId>>,
) -> (HashMap<String, Vec<u8>>, HashMap<AssetId, String>) {
    let mut virtual_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut asset_paths: HashMap<AssetId, String> = HashMap::new();
    let mut seq = 0usize;

    for store in [work_assets, extra_assets] {
        for (id, asset) in &store.items {
            if let Some(allowed) = filter
                && !allowed.contains(id)
            {
                continue;
            }
            let spec = image_overrides.get(id).cloned().unwrap_or_default();
            if spec.placement == ImagePlacement::Hidden {
                continue;
            }
            let (mime, bytes) = prepare_image_for_print(asset, &spec);
            let ext = mime_to_ext(&mime);
            seq += 1;
            let vpath = format!("/assets/a{seq:04}.{ext}");
            asset_paths.insert(id.clone(), vpath.clone());
            virtual_files.insert(vpath, bytes);
        }
    }
    (virtual_files, asset_paths)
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
    asset_paths: &HashMap<AssetId, String>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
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

    let header_body = build_header_snippet(l, header_left, &book.title);
    let footer_body = build_footer_snippet(l);
    let heading_rule = build_heading_rule(l);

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

#let quire-is-chapter-open-page() = {{
  let starts = query(selector(<quire-chapter-top>).after(here()))
  starts.len() > 0 and starts.first().location().page() == here().page()
}}

#set page(
  width: {w}mm,
  height: {h}mm,
  binding: left,
  margin: (inside: {mi}mm, outside: {mo}mm, top: {mt}mm, bottom: {mb}mm),
  header-ascent: 28%,
  footer-descent: 32%,
  header: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() or quire-is-chapter-open-page() {{ return }}
    {header_body}
  }},
  footer: context {{
    let p = counter(page).get().first()
    if p < {min_p} or quire-is-blank-page() {{ return }}
    {footer_body}
  }},
)
#set text(
  font: "{font}",
  size: {size}pt,
  lang: "{lang}",
  hyphenate: {hyphenate},
  costs: (widow: {cost_pct}, orphan: {cost_pct}),
)
#set par(
  justify: {justify},
  leading: {leading_gap}pt,
  spacing: {leading_gap}pt,
  first-line-indent: (amount: {indent}em, all: false),
)
{heading_rule}
#show heading.where(level: 2): it => block(above: 5mm, below: 2.5mm, width: 100%, sticky: true)[
  #text(size: 11.5pt, weight: "semibold")[#it.body]
]

// Pure-Typst drop-cap wrapper (works for both woodcut images and typographic initials).
#let quire-dropcap(cap, lines: 3, gap: 2mm, text-body) = layout(avail => {{
  let line-h = {leading}pt
  let cap-h = line-h * lines - ({leading}pt - {size}pt)
  let cap-box = box(height: cap-h, cap)
  let cap-w = measure(cap-box).width
  let narrow-w = avail.width - cap-w - gap
  let words = text-body.split(" ")
  let wrapped = ()
  let idx = 0
  for _ in range(lines) {{
    if idx >= words.len() {{ break }}
    let cur = words.at(idx)
    idx += 1
    while idx < words.len() {{
      let cand = cur + " " + words.at(idx)
      if measure(cand).width <= narrow-w {{
        cur = cand
        idx += 1
      }} else {{
        break
      }}
    }}
    wrapped.push(cur)
  }}
  let has-rest = idx < words.len()
  let rest = if has-rest {{ words.slice(idx).join(" ") }} else {{ "" }}
  block(above: 0pt, below: {leading_gap}pt)[
    #grid(
      columns: (cap-w, gap, 1fr),
      align: (top + left, top, top + left),
      cap-box,
      [],
      box(width: 100%, height: cap-h + 2.5pt, clip: true)[
        #set par(first-line-indent: 0pt, justify: {justify}, leading: {leading_gap}pt, spacing: 0pt)
        #for (i, ln) in wrapped.enumerate() {{
          [#ln]
          if i + 1 < wrapped.len() or has-rest {{
            linebreak(justify: {justify})
          }}
        }}
      ]
    )
    #if has-rest {{
      v(1pt, weak: false)
      par(first-line-indent: 0pt, justify: {justify})[#rest]
    }}
  ]
}})
"#,
        title = escape_typst_string(&book.title),
        w = l.trim_width_mm,
        h = l.trim_height_mm,
        mi = l.margin_inner_mm,
        mo = l.margin_outer_mm,
        mt = l.margin_top_mm,
        mb = l.margin_bottom_mm,
        min_p = min_numbered_page,
        header_body = header_body,
        footer_body = footer_body,
        font = escape_typst_string(&l.font_family),
        size = l.font_size_pt,
        lang = work
            .metadata
            .language
            .as_deref()
            .unwrap_or("en")
            .split('-')
            .next()
            .unwrap_or("en"),
        hyphenate = l.hyphenate,
        cost_pct = cost_pct,
        justify = l.justify,
        leading = l.leading_pt,
        leading_gap = (l.leading_pt - l.font_size_pt).max(1.0),
        indent = l.indent_em,
        heading_rule = heading_rule,
    );

    if l.include_title_page {
        let _ = writeln!(
            out,
            r#"#align(center + horizon)[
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

    if book.toc.enabled {
        emit_recto_break(&mut out);
        out.push_str("#metadata(true) <quire-chapter-top>\n");
        emit_toc(&mut out, &book.toc);
    }

    for (idx, node) in nodes.iter().enumerate() {
        emit_chapter(
            &mut out,
            node,
            idx == 0 && (l.include_title_page || book.toc.enabled),
            idx > 0,
            l,
            asset_paths,
            image_overrides,
        );
    }

    out
}

fn emit_recto_break(out: &mut String) {
    out.push_str("#metadata(\"start\") <quire-bg>\n");
    out.push_str("#pagebreak(to: \"odd\", weak: true)\n");
    out.push_str("#metadata(\"end\") <quire-bg>\n");
}

fn emit_toc(out: &mut String, toc: &crate::model::TocConfig) {
    let title = escape_typst_markup(&toc.title);
    let depth = toc.depth.clamp(1, 3);
    match toc.style {
        TocStyle::Classic => {
            let _ = writeln!(
                out,
                "#outline(title: [{title}], depth: {depth}, indent: 1em)\n"
            );
        }
        TocStyle::Clean => {
            let _ = writeln!(
                out,
                "#[\n  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), it.body() + h(1fr) + it.page()))\n  #outline(title: [{title}], depth: {depth}, indent: 1em)\n]\n"
            );
        }
        TocStyle::Compact => {
            let _ = writeln!(
                out,
                "#[\n  #set text(size: 8.8pt)\n  #set par(leading: 2.2pt, spacing: 2.4pt)\n  #outline(title: [{title}], depth: {depth}, indent: 0.8em)\n]\n"
            );
        }
    }
}

fn build_header_snippet(l: &LayoutSpec, header_left: &str, book_title: &str) -> String {
    let left_txt = escape_typst_markup(header_left);
    let right_txt = escape_typst_markup(book_title);

    match (l.running_headers, l.folio_position) {
        (false, FolioPosition::TopOuter) => r#"set text(size: 8.5pt)
    if calc.even(p) { align(left)[#p] } else { align(right)[#p] }"#
            .to_string(),
        (false, _) => String::new(),
        (true, FolioPosition::TopOuter) => format!(
            r#"set text(size: 8pt)
    if calc.even(p) {{
      grid(columns: (auto, 1fr), [#p], align(right)[#emph[{left_txt}]])
    }} else {{
      let ch = query(selector(heading.where(level: 1)).before(here()))
      let title = if ch.len() > 0 {{ ch.last().body }} else {{ [{right_txt}] }}
      grid(columns: (1fr, auto), align(left)[#emph[#title]], [#p])
    }}"#
        ),
        (true, _) => format!(
            r#"set text(size: 8pt, style: "italic")
    if calc.even(p) {{
      align(left)[{left_txt}]
    }} else {{
      let ch = query(selector(heading.where(level: 1)).before(here()))
      if ch.len() > 0 {{ align(right)[#ch.last().body] }} else {{ align(right)[{right_txt}] }}
    }}"#
        ),
    }
}

fn build_footer_snippet(l: &LayoutSpec) -> String {
    match l.folio_position {
        FolioPosition::BottomCenter => {
            "set text(size: 8.5pt)\n    align(center)[#p]".to_string()
        }
        FolioPosition::BottomOuter => {
            "set text(size: 8.5pt)\n    if calc.even(p) { align(left)[#p] } else { align(right)[#p] }"
                .to_string()
        }
        FolioPosition::TopOuter => {
            // Classic craft convention: when folios live in top-outer header, put folio centered at foot ONLY on chapter-open pages.
            "if not quire-is-chapter-open-page() { return }\n    set text(size: 8.5pt)\n    align(center)[#p]"
                .to_string()
        }
    }
}

fn build_heading_rule(l: &LayoutSpec) -> String {
    let top = l.chapter_top_space_mm.max(0.0);
    match l.chapter_heading_style {
        ChapterHeadingStyle::Centered => format!(
            r#"#show heading.where(level: 1): it => block(above: {top}mm, below: 8mm, width: 100%, sticky: true)[
  #align(center)[#text(size: 15pt, weight: "regular", tracking: 0.04em)[#it.body]]
]"#
        ),
        ChapterHeadingStyle::Left => format!(
            r#"#show heading.where(level: 1): it => block(above: {top}mm, below: 7mm, width: 100%, sticky: true)[
  #align(left)[#text(size: 15pt, weight: "semibold", tracking: 0.02em)[#it.body]]
]"#
        ),
        ChapterHeadingStyle::Ornamental => format!(
            r#"#show heading.where(level: 1): it => block(above: {top}mm, below: 8mm, width: 100%, sticky: true)[
  #align(center)[
    #text(size: 15pt, weight: "regular", tracking: 0.05em)[#it.body]
    #v(2.5mm)
    #line(length: 28mm, stroke: 0.45pt)
  ]
]"#
        ),
    }
}

fn emit_chapter(
    out: &mut String,
    node: &LiteraryNode,
    after_front_matter: bool,
    has_previous_chapter: bool,
    layout: &LayoutSpec,
    asset_paths: &HashMap<AssetId, String>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) {
    match layout.chapter_start {
        ChapterStart::Recto => {
            if after_front_matter || has_previous_chapter {
                emit_recto_break(out);
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
        }
        ChapterStart::NextPage => {
            if after_front_matter || has_previous_chapter {
                out.push_str("#pagebreak(weak: true)\n");
            }
            out.push_str("#metadata(true) <quire-chapter-top>\n");
        }
        ChapterStart::SamePage => {
            if after_front_matter {
                emit_recto_break(out);
                out.push_str("#metadata(true) <quire-chapter-top>\n");
            } else if has_previous_chapter {
                let _ = writeln!(
                    out,
                    "#v({:.2}mm, weak: true)",
                    layout.chapter_break_space_mm.max(2.0)
                );
            } else {
                out.push_str("#metadata(true) <quire-chapter-top>\n");
            }
        }
    }

    let override_cfg = layout.chapter_overrides.get(&node.id);
    let has_override = override_cfg
        .map(|o| o.leading_delta_pt.abs() > 1e-6 || o.tracking_em.abs() > 1e-6)
        .unwrap_or(false);

    if has_override {
        out.push_str("#[\n");
        if let Some(ov) = override_cfg {
            if ov.leading_delta_pt.abs() > 1e-6 {
                let gap = (layout.leading_pt + ov.leading_delta_pt - layout.font_size_pt).max(0.5);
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
    let _ = writeln!(out, "= {}\n", escape_typst_markup(&node.title));

    let mut drop_cap_applied = false;
    for block in &node.blocks {
        if !drop_cap_applied && let Block::Paragraph(inlines) = block {
            if try_emit_drop_cap_paragraph(out, inlines, layout, override_cfg, asset_paths) {
                drop_cap_applied = true;
                continue;
            }
            drop_cap_applied = true;
        }
        emit_block(out, block, layout, asset_paths, image_overrides);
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

fn try_emit_drop_cap_paragraph(
    out: &mut String,
    inlines: &[Inline],
    layout: &LayoutSpec,
    override_cfg: Option<&crate::model::ChapterOverride>,
    asset_paths: &HashMap<AssetId, String>,
) -> bool {
    let mut plain = String::new();
    for i in inlines {
        i.plain_text(&mut plain);
    }
    let trimmed = plain.trim();
    let mut chars = trimmed.chars();
    let Some(first_ch) = chars.next() else {
        return false;
    };
    let (initial_letter, rest_str) = if first_ch.is_alphabetic() {
        (first_ch.to_ascii_uppercase(), chars.as_str().trim_start())
    } else {
        return false;
    };

    if rest_str.split_whitespace().count() < 12 {
        return false;
    }

    if let Some(asset_id) = override_cfg.and_then(|o| o.drop_cap_asset.as_ref())
        && let Some(vpath) = asset_paths.get(asset_id)
    {
        let _ = writeln!(
            out,
            "#quire-dropcap(image(\"{}\", height: 100%), lines: 3, gap: 2mm, \"{}\")\n",
            escape_typst_string(vpath),
            escape_typst_string(rest_str),
        );
        return true;
    }

    match &layout.drop_cap {
        DropCapStyle::None => false,
        DropCapStyle::Typographic {
            font_family,
            lines,
            gap_mm,
        } => {
            let font = font_family.as_deref().unwrap_or(&layout.font_family);
            let lines = (*lines).clamp(2, 5);
            let cap_size = layout.leading_pt * f64::from(lines) * 0.92;
            let _ = writeln!(
                out,
                "#quire-dropcap(text(font: \"{}\", size: {:.2}pt, top-edge: \"cap-height\", bottom-edge: \"baseline\")[{}], lines: {}, gap: {:.2}mm, \"{}\")\n",
                escape_typst_string(font),
                cap_size,
                escape_typst_markup(&initial_letter.to_string()),
                lines,
                gap_mm,
                escape_typst_string(rest_str),
            );
            true
        }
        DropCapStyle::WoodcutImages {
            assets_by_letter,
            lines,
            gap_mm,
        } => {
            let Some(asset_id) = assets_by_letter.get(&initial_letter) else {
                return false;
            };
            let Some(vpath) = asset_paths.get(asset_id) else {
                return false;
            };
            let lines = (*lines).clamp(2, 5);
            let _ = writeln!(
                out,
                "#quire-dropcap(image(\"{}\", height: 100%), lines: {}, gap: {:.2}mm, \"{}\")\n",
                escape_typst_string(vpath),
                lines,
                gap_mm,
                escape_typst_string(rest_str),
            );
            true
        }
    }
}

fn emit_block(
    out: &mut String,
    block: &Block,
    layout: &LayoutSpec,
    asset_paths: &HashMap<AssetId, String>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) {
    match block {
        Block::Paragraph(inlines) => {
            emit_inlines(out, inlines);
            out.push_str("\n\n");
        }
        Block::Heading { level, content } => {
            let hashes = "=".repeat((*level).clamp(2, 4) as usize);
            out.push_str(&hashes);
            out.push(' ');
            emit_inlines(out, content);
            out.push_str("\n\n");
        }
        Block::SceneBreak => {
            if let Some(orn_id) = &layout.scene_break_asset
                && let Some(vpath) = asset_paths.get(orn_id)
            {
                let _ = writeln!(
                    out,
                    "#align(center)[#v(2.5mm)#image(\"{}\", height: 4.5mm)#v(2.5mm)]\n",
                    escape_typst_string(vpath)
                );
            } else {
                let _ = writeln!(
                    out,
                    "#align(center)[#v(2.5mm){} #v(2.5mm)]\n",
                    escape_typst_markup(&layout.scene_break_glyph)
                );
            }
        }
        Block::BlockQuote(blocks) => {
            out.push_str("#pad(left: 8mm, right: 4mm)[\n");
            for b in blocks {
                emit_block(out, b, layout, asset_paths, image_overrides);
            }
            out.push_str("]\n\n");
        }
        Block::Table { headers, rows } => {
            let cols = headers
                .len()
                .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                .max(1);
            let _ = writeln!(
                out,
                "#block(breakable: true, above: 3mm, below: 3mm)[#set text(size: 8.8pt)\n#table(columns: {cols}, stroke: (x: none, y: 0.35pt), inset: (x: 4pt, y: 3pt),"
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
            if spec.placement == ImagePlacement::Hidden {
                return;
            }
            let effective_caption = spec
                .caption_override
                .as_deref()
                .or(caption.as_deref())
                .filter(|c| !c.trim().is_empty());

            if let Some(vpath) = asset_paths.get(asset_id) {
                match spec.placement {
                    ImagePlacement::Inline => {
                        let w_pct = spec.width_percent.clamp(10.0, 100.0);
                        let _ = writeln!(
                            out,
                            "#figure(image(\"{}\", width: {:.1}%, fit: \"contain\"){})\n",
                            escape_typst_string(vpath),
                            w_pct,
                            effective_caption
                                .map(|c| format!(", caption: [{}]", escape_typst_markup(c)))
                                .unwrap_or_default()
                        );
                    }
                    ImagePlacement::FullPagePlate => {
                        out.push_str("#pagebreak(weak: true)\n");
                        let _ = writeln!(
                            out,
                            "#align(center + horizon)[#figure(image(\"{}\", width: 100%, height: 90%, fit: \"contain\"){})]\n#pagebreak(weak: true)\n",
                            escape_typst_string(vpath),
                            effective_caption
                                .map(|c| format!(", caption: [{}]", escape_typst_markup(c)))
                                .unwrap_or_default()
                        );
                    }
                    ImagePlacement::Hidden => {}
                }
            } else if !alt.is_empty() {
                let _ = writeln!(out, "#emph[[Image: {}]]\n", escape_typst_markup(alt));
            }
        }
    }
}

fn emit_inlines(out: &mut String, inlines: &[Inline]) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => out.push_str(&escape_typst_markup(s)),
            Inline::Emphasis(children) => {
                out.push_str("#emph[");
                emit_inlines(out, children);
                out.push(']');
            }
            Inline::Strong(children) => {
                out.push_str("#strong[");
                emit_inlines(out, children);
                out.push(']');
            }
            Inline::Superscript(s) => {
                out.push_str("#super[");
                out.push_str(&escape_typst_markup(s));
                out.push(']');
            }
            Inline::LineBreak => out.push_str("\\\n"),
        }
    }
}

fn escape_typst_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' | '#' | '[' | ']' | '*' | '_' | '`' | '$' | '<' | '>' | '@' | '~' | '/' | '='
            | '+' | '-' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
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
