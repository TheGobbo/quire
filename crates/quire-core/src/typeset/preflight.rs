//! Pre-compile content checks: unreadable layout assets, missing glyphs, missing style faces,
//! script and page direction mismatches, and drop caps skipped on connected scripts.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::diagnostics::StructuredWarning;
use crate::images::{ImageRole, plate_frame_mm_with_caption};
use crate::model::{
    AddedPageKind, AssetId, Block, Caption, ChapterHeadingOrnamentPosition, DropCapStyle,
    ImagePlacement, ImageSpec, Inline, LayoutSpec, LiteraryNode, MM_TO_PT, NodeId, OpeningLeadIn,
    OpeningLeadInStyle, PageDirection, PhysicalBook, SourceWritingMode, TextCase, TextDirection,
    Work, image_source_caption, is_cjk_traditionally_vertical_language, is_rtl_language,
    split_inline_lines, trim_blank_edge_lines,
};

use super::fonts::FontRegistry;
use super::markup::{
    PreparedAsset, chapter_label, chapter_ordinals, line_column_pt, resolve_end_page_lines_for_work,
};
use super::script_fonts::{is_cursive_joining_char, is_rtl_script_char};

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

fn is_ignorable_glyph_char(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(ch, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

struct MissingGlyphTracker {
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl MissingGlyphTracker {
    fn new(capacity: usize) -> Self {
        Self {
            checked_chars: HashSet::with_capacity(capacity),
            missing_chars: Vec::new(),
            missing_total: 0,
        }
    }

    fn check_char(&mut self, fonts: &FontRegistry, ch: char) {
        if self.checked_chars.insert(ch) && !fonts.has_glyph(ch) {
            self.missing_total += 1;
            if self.missing_chars.len() < 6 {
                self.missing_chars.push(ch);
            }
        }
    }

    fn scan_str(&mut self, fonts: &FontRegistry, s: &str) {
        for ch in s.chars() {
            if !is_ignorable_glyph_char(ch) {
                self.check_char(fonts, ch);
            }
        }
    }

    fn into_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples: String = self
            .missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        Some(StructuredWarning::missing_glyphs(
            self.missing_total,
            samples,
        ))
    }
}

struct FamilyGlyphTracker<'a> {
    font_family: &'a str,
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl<'a> FamilyGlyphTracker<'a> {
    fn new(font_family: &'a str) -> Self {
        Self {
            font_family,
            checked_chars: HashSet::with_capacity(64),
            missing_chars: Vec::new(),
            missing_total: 0,
        }
    }

    fn scan_str(&mut self, fonts: &FontRegistry, s: &str) {
        for ch in s.chars() {
            if !is_ignorable_glyph_char(ch)
                && self.checked_chars.insert(ch)
                && !fonts.family_has_glyph(self.font_family, ch)
            {
                self.missing_total += 1;
                if self.missing_chars.len() < 6 {
                    self.missing_chars.push(ch);
                }
            }
        }
    }

    fn scan_inlines(&mut self, fonts: &FontRegistry, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    self.scan_str(fonts, s);
                }
                Inline::Ruby { base, annotation } => {
                    self.scan_str(fonts, base);
                    self.scan_str(fonts, annotation);
                }
                Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
                    self.scan_inlines(fonts, ch);
                }
                Inline::LineBreak => {}
            }
        }
    }

    fn format_samples(&self) -> String {
        self.missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn into_heading_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples = self.format_samples();
        Some(StructuredWarning::chapter_heading_font_missing_glyphs(
            self.font_family.to_string(),
            self.missing_total,
            samples,
        ))
    }

    fn into_code_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples = self.format_samples();
        Some(StructuredWarning::monospace_font_missing_glyphs(
            self.font_family.to_string(),
            self.missing_total,
            samples,
        ))
    }
}

/// Inspects loaded faces for `family` via `ttf_parser` (`post.isFixedPitch` with advance-width
/// fallback for `'i'`, `'M'`, `'0'`) to detect proportional fonts chosen as `monospace_font`.
fn family_is_fixed_pitch(fonts: &FontRegistry, family: &str) -> bool {
    let Some(indices) = fonts.family_face_indices_lower(&family.trim().to_lowercase()) else {
        return true;
    };
    let all_fonts = fonts.fonts();
    let mut checked_any = false;
    for &idx in indices {
        let Some(font) = all_fonts.get(idx) else {
            continue;
        };
        let Ok(face) = ttf_parser::Face::parse(font.data().as_slice(), font.index()) else {
            continue;
        };
        checked_any = true;
        if face.is_monospaced() {
            return true;
        }
        if let (Some(gi), Some(gm), Some(g0)) = (
            face.glyph_index('i'),
            face.glyph_index('M'),
            face.glyph_index('0'),
        ) && let (Some(wi), Some(wm), Some(w0)) = (
            face.glyph_hor_advance(gi),
            face.glyph_hor_advance(gm),
            face.glyph_hor_advance(g0),
        ) && wi > 0
            && wi == wm
            && wm == w0
        {
            return true;
        }
    }
    !checked_any
}

/// Lazily initialized advance-width measurer for preformatted lines so books without code blocks
/// pay zero font-parsing overhead and books with code parse the face at most once.
struct PreformattedLineMeasurer<'a> {
    face: Option<ttf_parser::Face<'a>>,
    scale_pt_per_unit: f64,
    fallback_advance_pt: f64,
    cache: HashMap<char, f64>,
}

impl<'a> PreformattedLineMeasurer<'a> {
    fn for_layout(fonts: &'a FontRegistry, layout: &LayoutSpec) -> Self {
        let mono_loaded = layout.monospace_font().filter(|m| fonts.has_family(m));
        let (family, size_pt) = match mono_loaded {
            Some(mono) => (mono, layout.font_size_pt * 0.9),
            None => (layout.font_family.trim(), layout.font_size_pt),
        };
        let face = fonts
            .family_face_indices_lower(&family.to_lowercase())
            .or_else(|| {
                fonts.family_face_indices_lower(
                    &crate::model::layout::BUNDLED_DEFAULT_FONT.to_lowercase(),
                )
            })
            .and_then(|indices| {
                indices
                    .iter()
                    .filter_map(|&idx| fonts.fonts().get(idx))
                    .find_map(|f| ttf_parser::Face::parse(f.data().as_slice(), f.index()).ok())
            });
        let scale_pt_per_unit = face
            .as_ref()
            .map(|f| {
                let upem = f64::from(f.units_per_em().max(1));
                size_pt / upem
            })
            .unwrap_or(0.0);
        let fallback_advance_pt = size_pt * 0.55;
        Self {
            face,
            scale_pt_per_unit,
            fallback_advance_pt,
            cache: HashMap::with_capacity(96),
        }
    }

    fn char_width_pt(&mut self, ch: char) -> f64 {
        if let Some(&w) = self.cache.get(&ch) {
            return w;
        }
        let lookup = if ch == '\u{00A0}' { ' ' } else { ch };
        let w = self
            .face
            .as_ref()
            .and_then(|face| {
                let gid = face.glyph_index(lookup)?;
                let adv = face.glyph_hor_advance(gid)?;
                Some(f64::from(adv) * self.scale_pt_per_unit)
            })
            .unwrap_or(self.fallback_advance_pt);
        self.cache.insert(ch, w);
        w
    }

    fn inlines_width_pt(&mut self, inlines: &[Inline]) -> f64 {
        let mut total = 0.0;
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    for ch in s.chars() {
                        total += self.char_width_pt(ch);
                    }
                }
                Inline::Ruby { base, .. } => {
                    for ch in base.chars() {
                        total += self.char_width_pt(ch);
                    }
                }
                Inline::Emphasis(ch) | Inline::Strong(ch) => {
                    total += self.inlines_width_pt(ch);
                }
                Inline::Footnote(_) | Inline::LineBreak => {}
            }
        }
        total
    }
}

fn push_missing_body_font_warning(
    fonts: &FontRegistry,
    layout: &LayoutSpec,
    out: &mut Vec<StructuredWarning>,
) -> bool {
    let body_family = layout.font_family.trim();
    let has_body_family = fonts.has_family(body_family);
    if !has_body_family {
        out.push(StructuredWarning::font_fallback(
            body_family.to_string(),
            fonts.families().join(", "),
        ));
    }
    has_body_family
}

pub(super) fn collect_divider_warnings(
    layout: &LayoutSpec,
    container: &LiteraryNode,
    display_title: &str,
    fonts: &FontRegistry,
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<StructuredWarning> {
    let mut out = Vec::new();
    if let Some(aid) = layout.divider_page_assets.get(&container.id)
        && let Some(reason) = bad_assets.get(aid)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::DividerPage,
            aid.0.clone(),
            None,
            None,
            reason,
        ));
    }
    push_missing_body_font_warning(fonts, layout, &mut out);
    if !layout.divider_page_assets.contains_key(&container.id)
        && let Some(hf) = layout
            .chapter_heading_font
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        if !fonts.has_family(hf) {
            out.push(StructuredWarning::chapter_heading_font_fallback(
                hf.to_string(),
            ));
        } else {
            let mut heading_glyphs = FamilyGlyphTracker::new(hf);
            heading_glyphs.scan_str(fonts, display_title);
            if let Some(warning) = heading_glyphs.into_heading_warning() {
                out.push(warning);
            }
        }
    }
    let mut missing_glyphs = MissingGlyphTracker::new(display_title.len());
    missing_glyphs.scan_str(fonts, display_title);
    if let Some(warning) = missing_glyphs.into_warning() {
        out.push(warning);
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect_content_warnings(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    emit_dividers: bool,
    fonts: &FontRegistry,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<StructuredWarning> {
    let layout = &book.layout;
    // Filter out any legacy static CJK LTR-default hint saved inside older `.quire` archives
    // once the user has switched the volume to right-bound or RTL layout.
    let is_rtl =
        layout.page_direction == PageDirection::Rtl || layout.text_direction == TextDirection::Rtl;
    let mut out: Vec<StructuredWarning> = work
        .structured_import_warnings
        .iter()
        .filter(|w| {
            !(matches!(
                w.detail,
                Some(crate::diagnostics::WarningDetail::BookCjkDefaultLtr { .. })
            ) && is_rtl)
        })
        .cloned()
        .collect();

    if let Some(ref orn_id) = layout.chapter_heading_ornament_asset {
        if let Some(reason) = bad_assets.get(orn_id) {
            out.push(StructuredWarning::unreadable_layout_asset(
                ImageRole::ChapterHeadingOrnament,
                orn_id.0.clone(),
                None,
                None,
                reason,
            ));
        } else if layout.chapter_heading_ornament_position == ChapterHeadingOrnamentPosition::Behind
            && layout.chapter_heading_ornament_opacity < 0.999
            && prepared_assets
                .get(orn_id)
                .is_some_and(|pa| pa.faded_vpath.is_none())
        {
            out.push(StructuredWarning::heading_ornament_not_faded(
                orn_id.0.clone(),
            ));
        }
    }
    if let Some(ref sb_id) = layout.scene_break_asset
        && let Some(reason) = bad_assets.get(sb_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::SceneBreak,
            sb_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if layout.include_title_page
        && let Some(ref tp_id) = layout.title_page_asset
        && let Some(reason) = bad_assets.get(tp_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::TitlePage,
            tp_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if layout.include_end_page
        && let Some(ref ep_id) = layout.end_page_asset
        && let Some(reason) = bad_assets.get(ep_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::EndPage,
            ep_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if emit_dividers {
        for (nid, aid) in &layout.divider_page_assets {
            if let Some(reason) = bad_assets.get(aid) {
                out.push(StructuredWarning::unreadable_layout_asset(
                    ImageRole::DividerPage,
                    aid.0.clone(),
                    None,
                    Some(nid.0),
                    reason,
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
                out.push(StructuredWarning::unreadable_layout_asset(
                    ImageRole::DropCap,
                    aid.0.clone(),
                    Some(ch.to_string()),
                    None,
                    reason,
                ));
            }
        }
    }
    let body_family = layout.font_family.trim();
    let has_body_family = push_missing_body_font_warning(fonts, layout, &mut out);
    let mut heading_glyphs: Option<FamilyGlyphTracker<'_>> = None;
    if let Some(hf) = layout
        .chapter_heading_font
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !fonts.has_family(hf) {
            out.push(StructuredWarning::chapter_heading_font_fallback(
                hf.to_string(),
            ));
        } else {
            heading_glyphs = Some(FamilyGlyphTracker::new(hf));
        }
    }
    let code_glyphs_init = layout
        .monospace_font()
        .filter(|m| fonts.has_family(m))
        .map(FamilyGlyphTracker::new);
    if let DropCapStyle::Typographic {
        font_family: Some(ref dc_font),
        ..
    } = layout.drop_cap
    {
        let dc_trimmed = dc_font.trim();
        if !dc_trimmed.is_empty() && !fonts.has_family(dc_trimmed) {
            out.push(StructuredWarning::drop_cap_font_fallback(
                dc_trimmed.to_string(),
            ));
        }
    }

    struct ContentScan<'a> {
        fonts: &'a FontRegistry,
        work: &'a Work,
        layout: &'a LayoutSpec,
        image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
        bad_assets: &'a HashMap<AssetId, String>,
        body_family: &'a str,
        check_body_coverage: bool,
        body_checked_alpha: HashSet<char>,
        body_alpha_total: usize,
        body_family_covered_any: bool,
        uses_bold: bool,
        uses_italic: bool,
        uses_scene_break: bool,
        uses_preformatted: bool,
        code_glyphs: Option<FamilyGlyphTracker<'a>>,
        code_measurer: Option<PreformattedLineMeasurer<'a>>,
        code_exceed_count: usize,
        code_widest_pt: f64,
        code_widest_measure_pt: f64,
        rtl_letters: usize,
        ltr_letters: usize,
        missing_glyphs: MissingGlyphTracker,
        warned_svgs: HashSet<AssetId>,
        warned_bad: HashSet<AssetId>,
        warned_plate_captions: HashSet<AssetId>,
        warnings: Vec<StructuredWarning>,
    }

    impl ContentScan<'_> {
        fn scan_str(&mut self, s: &str, count_script: bool) {
            for ch in s.chars() {
                if is_ignorable_glyph_char(ch) {
                    continue;
                }
                if count_script && ch.is_alphabetic() {
                    self.body_alpha_total += 1;
                    if self.check_body_coverage
                        && !self.body_family_covered_any
                        && self.body_checked_alpha.insert(ch)
                        && self.fonts.family_has_glyph(self.body_family, ch)
                    {
                        self.body_family_covered_any = true;
                    }
                    if is_rtl_script_char(ch) {
                        self.rtl_letters += 1;
                    } else {
                        self.ltr_letters += 1;
                    }
                }
                self.missing_glyphs.check_char(self.fonts, ch);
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

        fn scan_blocks(
            &mut self,
            node_id: NodeId,
            node_title: &str,
            path_prefix: &[usize],
            quote_depth: usize,
            blocks: &[Block],
        ) {
            let mut idx = 0usize;
            while idx < blocks.len() {
                let block = &blocks[idx];
                match block {
                    Block::Paragraph {
                        content: inlines, ..
                    }
                    | Block::Heading {
                        content: inlines, ..
                    } => self.scan_inlines(inlines),
                    Block::Preformatted { content, .. } => {
                        self.uses_preformatted = true;
                        self.scan_inlines(content);
                        if let Some(ref mut cg) = self.code_glyphs {
                            cg.scan_inlines(self.fonts, content);
                        }
                        let measure_pt = line_column_pt(self.layout, quote_depth);
                        let measurer = self.code_measurer.get_or_insert_with(|| {
                            PreformattedLineMeasurer::for_layout(self.fonts, self.layout)
                        });
                        for line in trim_blank_edge_lines(split_inline_lines(content)) {
                            let width_pt = measurer.inlines_width_pt(&line);
                            if width_pt > measure_pt + 0.5 {
                                self.code_exceed_count += 1;
                                if width_pt > self.code_widest_pt {
                                    self.code_widest_pt = width_pt;
                                    self.code_widest_measure_pt = measure_pt;
                                }
                            }
                        }
                    }
                    Block::SceneBreak => {
                        self.uses_scene_break = true;
                    }
                    Block::BlockQuote(inner) => {
                        let mut next = Vec::with_capacity(path_prefix.len() + 1);
                        next.extend_from_slice(path_prefix);
                        next.push(idx);
                        self.scan_blocks(node_id, node_title, &next, quote_depth + 1, inner);
                    }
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
                    Block::Image { asset_id, .. } => {
                        let spec = self.image_overrides.get(asset_id);
                        let hidden = spec.is_some_and(|s| s.placement == ImagePlacement::Hidden);
                        let source = image_source_caption(blocks, idx);
                        let consumed_caption =
                            !hidden && matches!(source, Some(Caption::Paired(_)));
                        let printed = match spec {
                            Some(s) if !s.occurrence_caption_overrides.is_empty() => {
                                let mut path = Vec::with_capacity(path_prefix.len() + 1);
                                path.extend_from_slice(path_prefix);
                                path.push(idx);
                                let occ_key = ImageSpec::occurrence_key_path(node_id, &path);
                                s.resolve_caption_for_key(&occ_key, source)
                            }
                            Some(s) => s.resolve_caption(source),
                            None => source,
                        };
                        if !hidden {
                            match printed {
                                Some(Caption::Text(c)) => self.scan_str(c, false),
                                Some(Caption::Paired(inlines)) => self.scan_inlines(inlines),
                                None => {}
                            }
                        }
                        if let Some(s) = spec
                            && s.placement == ImagePlacement::FullPagePlate
                            && let Some(cap) = printed
                        {
                            let plain = cap.plain_text();
                            let (_, overflows) =
                                plate_frame_mm_with_caption(self.layout, s.plate_fit, Some(&plain));
                            if overflows && self.warned_plate_captions.insert(asset_id.clone()) {
                                self.warnings.push(StructuredWarning::plate_caption_long(
                                    asset_id.0.clone(),
                                ));
                            }
                        }
                        if !hidden
                            && let Some(reason) = self.bad_assets.get(asset_id)
                            && self.warned_bad.insert(asset_id.clone())
                        {
                            self.warnings.push(StructuredWarning::unreadable_image(
                                asset_id.0.clone(),
                                node_title.to_string(),
                                reason,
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
                            self.warnings
                                .push(StructuredWarning::svg_ignores_raster_settings(
                                    asset_id.0.clone(),
                                ));
                        }
                        idx += if consumed_caption { 2 } else { 1 };
                        continue;
                    }
                }
                idx += 1;
            }
        }
    }

    let mut scan = ContentScan {
        fonts,
        work,
        layout,
        image_overrides,
        bad_assets,
        body_family,
        check_body_coverage: has_body_family,
        body_checked_alpha: HashSet::new(),
        body_alpha_total: 0,
        body_family_covered_any: false,
        uses_bold: false,
        uses_italic: false,
        uses_scene_break: false,
        uses_preformatted: false,
        code_glyphs: code_glyphs_init,
        code_measurer: None,
        code_exceed_count: 0,
        code_widest_pt: 0.0,
        code_widest_measure_pt: 0.0,
        rtl_letters: 0,
        ltr_letters: 0,
        missing_glyphs: MissingGlyphTracker::new(256),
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
        let toc_title = book.toc.effective_title(work.effective_language());
        scan.scan_str(toc_title, false);
        if let Some(ref mut hg) = heading_glyphs {
            hg.scan_str(fonts, toc_title);
        }
    }
    let resolved_titles = work.resolved_titles();
    if emit_dividers {
        let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
        let mut seen_dividers = HashSet::new();
        for node in nodes {
            if let Some(ancestors) = ancestors_map.get(&node.id) {
                for &(anc_id, anc) in ancestors.iter().take(2) {
                    if seen_dividers.insert((anc_id, anc)) {
                        scan.scan_str(anc, false);
                        if !layout.divider_page_assets.contains_key(&anc_id)
                            && let Some(ref mut hg) = heading_glyphs
                        {
                            hg.scan_str(fonts, anc);
                        }
                    }
                }
            }
        }
        if layout.include_end_page && layout.end_page_asset.is_none() {
            let end_lines = resolve_end_page_lines_for_work(work, book);
            scan.scan_str(&end_lines.title, false);
            if let Some(ref sub) = end_lines.subtitle {
                scan.scan_str(sub, false);
            }
        }
    }
    for page in &layout.added_pages {
        if !page.enabled {
            continue;
        }
        if page.kind != AddedPageKind::BlankLeaf {
            scan.scan_str(&page.name, false);
        }
        if let Some(ref h) = page.heading {
            scan.scan_str(h, false);
        }
        if let Some(ref b) = page.text {
            scan.scan_str(b, false);
        }
        if let Some(ref s) = page.source {
            scan.scan_str(s, false);
        }
    }

    let mut skipped_cursive_drop_cap = false;
    let ordinals = chapter_ordinals(work);
    for node in nodes {
        let display_title = resolved_titles
            .get(&node.id)
            .map(String::as_str)
            .unwrap_or(node.title.as_str());
        scan.scan_str(display_title, false);
        if let Some(ref mut hg) = heading_glyphs {
            hg.scan_str(fonts, display_title);
        }
        if let Some(label) = ordinals
            .get(&node.id)
            .and_then(|&n| chapter_label(layout, work.effective_language(), n, display_title))
        {
            scan.scan_str(&label, false);
            if let Some(ref mut hg) = heading_glyphs {
                hg.scan_str(fonts, &label);
            }
        }
        scan.scan_blocks(node.id, display_title, &[], 0, &node.blocks);
        let has_dc = !matches!(layout.drop_cap, DropCapStyle::None)
            || layout
                .chapter_overrides
                .get(&node.id)
                .and_then(|o| o.drop_cap_asset.as_ref())
                .is_some();
        if has_dc
            && !skipped_cursive_drop_cap
            && let Some(Block::Paragraph {
                content: inlines, ..
            }) = node
                .blocks
                .iter()
                .find(|b| matches!(b, Block::Paragraph { align: None, .. }))
            && first_alphabetic_char(inlines).is_some_and(is_cursive_joining_char)
        {
            skipped_cursive_drop_cap = true;
        }
    }
    if scan.uses_scene_break && layout.scene_break_asset.is_none() {
        scan.scan_str(&layout.scene_break_glyph, false);
    }
    if scan.uses_preformatted {
        match layout.monospace_font() {
            Some(mono) if !fonts.has_family(mono) => scan
                .warnings
                .push(StructuredWarning::monospace_font_fallback(mono.to_string())),
            Some(mono) => {
                if !family_is_fixed_pitch(fonts, mono) {
                    scan.warnings
                        .push(StructuredWarning::monospace_font_not_fixed_pitch(
                            mono.to_string(),
                        ));
                }
            }
            None => scan
                .warnings
                .push(StructuredWarning::preformatted_without_monospace_font()),
        }
        if scan.code_exceed_count > 0 {
            scan.warnings
                .push(StructuredWarning::preformatted_lines_exceed_measure(
                    scan.code_exceed_count,
                    scan.code_widest_pt / MM_TO_PT,
                    scan.code_widest_measure_pt / MM_TO_PT,
                ));
        }
    }

    let mut out = scan.warnings;
    if has_body_family && scan.body_alpha_total > 0 && !scan.body_family_covered_any {
        out.push(StructuredWarning::body_font_no_coverage(
            body_family.to_string(),
        ));
    }
    if skipped_cursive_drop_cap {
        out.push(StructuredWarning::drop_cap_cursive_skipped());
    }
    // Emit an explicit informational note whenever small caps are synthesized because the chosen
    // loaded font lacks an OpenType `smcp` feature.
    {
        let mut drawn_sc_families: Vec<String> = Vec::new();
        let mut push_drawn = |fam: &str| {
            if !drawn_sc_families
                .iter()
                .any(|f| f.eq_ignore_ascii_case(fam))
            {
                drawn_sc_families.push(fam.to_string());
                out.push(StructuredWarning::drawn_small_caps(fam.to_string()));
            }
        };
        let eff_heading_family = layout
            .chapter_heading_font
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty() && fonts.has_family(f))
            .unwrap_or(body_family);
        if layout.chapter_title_case == TextCase::SmallCaps
            && fonts.has_family(eff_heading_family)
            && !fonts.family_has_small_caps(eff_heading_family)
        {
            push_drawn(eff_heading_family);
        }
        let body_uses_small_caps = (layout.running_headers
            && layout.running_head_case == TextCase::SmallCaps)
            || (layout.opening_lead_in != OpeningLeadIn::None
                && layout.opening_lead_in_style == OpeningLeadInStyle::SmallCaps);
        if has_body_family && body_uses_small_caps && !fonts.family_has_small_caps(body_family) {
            push_drawn(body_family);
        }
    }

    let eff_lang = work.effective_language().unwrap_or("");
    if is_rtl_language(eff_lang) && layout.text_direction == TextDirection::Ltr {
        out.push(StructuredWarning::book_rtl_text_direction_mismatch(
            eff_lang.to_string(),
        ));
    } else if layout.text_direction == TextDirection::Ltr
        && scan.rtl_letters >= 50
        && scan.rtl_letters > scan.ltr_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::body_script_direction_mismatch(
            true,
            scan.rtl_letters,
            scan.ltr_letters,
        ));
    } else if layout.text_direction == TextDirection::Rtl
        && scan.ltr_letters >= 50
        && scan.ltr_letters > scan.rtl_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::body_script_direction_mismatch(
            false,
            scan.rtl_letters,
            scan.ltr_letters,
        ));
    }

    if layout.text_direction == TextDirection::Rtl && layout.page_direction == PageDirection::Ltr {
        out.push(StructuredWarning::text_page_direction_mismatch(true));
    } else if layout.text_direction == TextDirection::Ltr
        && layout.page_direction == PageDirection::Rtl
        && !is_cjk_traditionally_vertical_language(eff_lang)
    {
        out.push(StructuredWarning::text_page_direction_mismatch(false));
    }
    if is_cjk_traditionally_vertical_language(eff_lang)
        && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
        && work.source_page_direction.is_none()
        && layout.page_direction == PageDirection::Ltr
        && layout.text_direction == TextDirection::Ltr
    {
        out.push(StructuredWarning::book_cjk_default_ltr(
            eff_lang.to_string(),
        ));
    }
    if has_body_family && scan.uses_bold && !fonts.family_has_bold(body_family) {
        out.push(StructuredWarning::font_missing_style_face(
            body_family.to_string(),
            false,
        ));
    }
    if has_body_family && scan.uses_italic && !fonts.family_has_italic(body_family) {
        out.push(StructuredWarning::font_missing_style_face(
            body_family.to_string(),
            true,
        ));
    }
    if let Some(warning) = heading_glyphs.and_then(FamilyGlyphTracker::into_heading_warning) {
        out.push(warning);
    }
    if scan.uses_preformatted
        && let Some(warning) = scan
            .code_glyphs
            .and_then(FamilyGlyphTracker::into_code_warning)
    {
        out.push(warning);
    }
    if let Some(warning) = scan.missing_glyphs.into_warning() {
        out.push(warning);
    }

    out
}
