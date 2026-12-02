use std::collections::{BTreeMap, HashMap, HashSet};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontStyle};
use typst::utils::LazyHash;
use typst::{Library, World};

use crate::images::plate_frame_mm_with_caption;
use crate::model::{
    AssetId, Block, Caption, DropCapStyle, ImagePlacement, ImageSpec, Inline, LayoutSpec,
    LiteraryNode, PageDirection, PhysicalBook, SourceWritingMode, TextDirection, Work,
    image_source_caption, is_cjk_traditionally_vertical_language, is_rtl_language,
    primary_lang_subtag,
};

use super::markup::{escape_typst_string, resolve_end_page_lines};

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
        for font in Font::iter(data) {
            let info = font.info().clone();
            let fam_lower = info.family.to_ascii_lowercase();
            if !families.contains(&fam_lower) {
                families.push(fam_lower);
            }
            self.book.push(info);
            self.fonts.push(font);
            added += 1;
        }
        (added, families)
    }

    /// Appends all font faces from another registry via cheap `Arc`-backed `Font` clones
    /// (allows cached system default fonts to share memory across sessions without duplicating buffers).
    pub fn extend_from(&mut self, other: &FontRegistry) -> usize {
        if other.fonts.is_empty() {
            return 0;
        }
        for font in &other.fonts {
            self.book.push(font.info().clone());
            self.fonts.push(font.clone());
        }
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

pub(super) fn collect_cjk_ext_b_chars(nodes: &[&LiteraryNode]) -> Vec<char> {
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

pub(super) struct QuireWorld<'a> {
    library: &'a LazyHash<Library>,
    book: &'a LazyHash<FontBook>,
    fonts: &'a [Font],
    main: FileId,
    source: Source,
    files: HashMap<FileId, Bytes>,
}

impl<'a> QuireWorld<'a> {
    pub(super) fn new(
        library: &'a LazyHash<Library>,
        markup: String,
        fonts: &'a FontRegistry,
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
            book: &fonts.book,
            fonts: &fonts.fonts,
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
        self.book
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

pub(super) fn is_rtl_script_char(ch: char) -> bool {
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

pub(super) fn is_cursive_joining_char(ch: char) -> bool {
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

pub(super) fn collect_content_warnings(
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
        layout: &'a LayoutSpec,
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
        warned_plate_captions: HashSet<AssetId>,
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
            for (idx, block) in blocks.iter().enumerate() {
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
                        // A paired caption paragraph is scanned as a paragraph of its own.
                        let source = caption.as_deref().map(Caption::Text);
                        let printed = match spec {
                            Some(s) => s.resolve_caption(source),
                            None => source,
                        };
                        if !hidden && let Some(Caption::Text(c)) = printed {
                            self.scan_str(c, false);
                        }
                        if let Some(s) = spec
                            && s.placement == ImagePlacement::FullPagePlate
                        {
                            let plate_source = image_source_caption(blocks, idx);
                            if let Some(cap) = s.resolve_caption(plate_source) {
                                let plain = cap.plain_text();
                                let (_, overflows) = plate_frame_mm_with_caption(
                                    self.layout,
                                    s.plate_fit,
                                    Some(&plain),
                                );
                                if overflows && self.warned_plate_captions.insert(asset_id.clone())
                                {
                                    self.warnings.push(format!(
                                        "plate caption for '{}' is very long for this trim size and may clip at the bottom edge; shorten the caption or use a larger trim",
                                        asset_id.0
                                    ));
                                }
                            }
                        }
                        if !hidden
                            && let Some(reason) = self.bad_assets.get(asset_id)
                            && self.warned_bad.insert(asset_id.clone())
                        {
                            self.warnings.push(format!(
                                "unreadable image '{}' in '{}' ({reason}); skipped with placeholder; replace asset or set placement to 'hidden'",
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
        layout,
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
        warned_plate_captions: HashSet::new(),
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
            "book language '{eff_lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout; set page_direction: 'rtl' if you prefer right-bound pages"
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

pub(super) fn build_font_list_expr(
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
