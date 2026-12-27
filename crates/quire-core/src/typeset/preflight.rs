//! Pre-compile content checks: unreadable layout assets, missing glyphs, missing style faces,
//! script and page direction mismatches, and drop caps skipped on connected scripts.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::images::{ImageRole, plate_frame_mm_with_caption, prints_ornament};
use crate::model::{
    AddedPageKind, AssetId, Block, Caption, ChapterNumbers, DropCapStyle, ImagePlacement,
    ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId, OpeningLeadIn, OpeningLeadInStyle,
    PageDirection, PhysicalBook, SourceWritingMode, TextCase, TextDirection, Work,
    is_cjk_traditionally_vertical_language, is_rtl_language,
};
use crate::structure::{VolumeDivider, VolumeOpenings};

use super::fonts::FontRegistry;
use super::markup::{
    PreparedAsset, divider_artwork, page_artwork, resolve_end_page_lines_for_work,
};
use super::script_fonts::{
    FontScanText, is_cursive_joining_char, is_ignorable_glyph_char, is_rtl_script_char,
};

pub(crate) struct MissingGlyphTracker {
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl MissingGlyphTracker {
    pub(crate) fn new(capacity: usize) -> Self {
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

    pub(crate) fn scan_str(&mut self, fonts: &FontRegistry, s: &str) -> bool {
        let before = self.missing_total;
        for ch in s.chars() {
            if !is_ignorable_glyph_char(ch) {
                self.check_char(fonts, ch);
            }
        }
        self.missing_total > before
    }

    pub(crate) fn into_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples: String = self
            .missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        Some(StructuredWarning::from(WarningDetail::MissingGlyphs {
            distinct_count: self.missing_total,
            samples,
        }))
    }
}

pub(super) struct FamilyGlyphTracker<'a> {
    font_family: &'a str,
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl<'a> FamilyGlyphTracker<'a> {
    pub(super) fn new(font_family: &'a str) -> Self {
        Self {
            font_family,
            checked_chars: HashSet::with_capacity(64),
            missing_chars: Vec::new(),
            missing_total: 0,
        }
    }

    pub(super) fn scan_str(&mut self, fonts: &FontRegistry, s: &str) -> bool {
        let before = self.missing_total;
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
        self.missing_total > before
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
        Some(StructuredWarning::from(
            WarningDetail::ChapterHeadingFontMissingGlyphs {
                font_family: self.font_family.to_string(),
                count: self.missing_total,
                samples,
            },
        ))
    }

    pub(super) fn into_code_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples = self.format_samples();
        Some(StructuredWarning::from(
            WarningDetail::MonospaceFontMissingGlyphs {
                font_family: self.font_family.to_string(),
                count: self.missing_total,
                samples,
            },
        ))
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
        out.push(StructuredWarning::from(WarningDetail::FontFallback {
            requested_font: body_family.to_string(),
            loaded_fonts: fonts.families().join(", "),
        }));
    }
    has_body_family
}

/// Reports the ornament set for `role` when it cannot print as set: the picture does not load, or
/// it prints behind the title at full strength because it could not be faded.
pub(super) fn push_ornament_warning(
    role: ImageRole,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    bad_assets: &HashMap<AssetId, String>,
    out: &mut Vec<StructuredWarning>,
) {
    let Some(ornament) = layout.title_ornaments().find(|o| o.role == role) else {
        return;
    };
    let asset_id = ornament.asset.0.clone();
    if let Some(reason) = bad_assets.get(ornament.asset) {
        out.push(StructuredWarning::unreadable_layout_asset(
            role, asset_id, None, None, reason,
        ));
    } else if let Some(opacity) = ornament.fade()
        && prepared_assets
            .get(ornament.asset)
            .is_some_and(|pa| pa.faded_vpath(opacity).is_none())
    {
        out.push(StructuredWarning::from(
            WarningDetail::HeadingOrnamentNotFaded { role, asset_id },
        ));
    }
}

/// Reports every ornament that a volume with these `openings` prints other than as set.
pub(crate) fn push_volume_ornament_warnings(
    layout: &LayoutSpec,
    openings: &VolumeOpenings,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    bad_assets: &HashMap<AssetId, String>,
    out: &mut Vec<StructuredWarning>,
) {
    let loads = |id: &AssetId| prepared_assets.contains_key(id);
    for ornament in layout.title_ornaments() {
        if prints_ornament(layout, ornament.role, openings, &loads) {
            push_ornament_warning(ornament.role, layout, prepared_assets, bad_assets, out);
        }
    }
}

/// Reports the full-page artwork of these `dividers` that does not load.
pub(crate) fn push_divider_artwork_warnings(
    layout: &LayoutSpec,
    dividers: &[VolumeDivider],
    bad_assets: &HashMap<AssetId, String>,
    out: &mut Vec<StructuredWarning>,
) {
    for divider in dividers {
        if let Some(asset) = layout.divider_page_assets.get(&divider.id)
            && let Some(reason) = bad_assets.get(asset)
        {
            out.push(StructuredWarning::unreadable_layout_asset(
                ImageRole::DividerPage,
                asset.0.clone(),
                None,
                Some(divider.id.0),
                reason,
            ));
        }
    }
}

pub(super) fn collect_divider_warnings(
    layout: &LayoutSpec,
    container: &LiteraryNode,
    display_title: &str,
    fonts: &FontRegistry,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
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
    let prints_title = divider_artwork(layout, container.id, prepared_assets).is_none();
    if prints_title {
        push_ornament_warning(
            ImageRole::DividerOrnament,
            layout,
            prepared_assets,
            bad_assets,
            &mut out,
        );
    }
    push_missing_body_font_warning(fonts, layout, &mut out);
    if prints_title
        && let Some(hf) = layout
            .chapter_heading_font
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        if !fonts.has_family(hf) {
            out.push(StructuredWarning::from(
                WarningDetail::ChapterHeadingFontFallback {
                    requested_font: hf.to_string(),
                },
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
    continued_containers: &BTreeSet<NodeId>,
    chapter_numbers: &ChapterNumbers,
) -> Vec<StructuredWarning> {
    let layout = &book.layout;
    let resolved_titles = work.resolved_titles_for(layout, chapter_numbers);
    let text = FontScanText::new(
        work,
        &resolved_titles,
        image_overrides,
        emit_dividers,
        super::SceneArtwork::Prepared(prepared_assets),
        chapter_numbers,
    );
    let openings = text.volume_openings(nodes, continued_containers);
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

    if let Some(openings) = &openings {
        push_volume_ornament_warnings(layout, openings, prepared_assets, bad_assets, &mut out);
    } else {
        // The preview of a chapter prints none of the pages around it.
        push_ornament_warning(
            ImageRole::ChapterHeadingOrnament,
            layout,
            prepared_assets,
            bad_assets,
            &mut out,
        );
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
    if let Some(openings) = &openings {
        push_divider_artwork_warnings(layout, &openings.dividers, bad_assets, &mut out);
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
            out.push(StructuredWarning::from(
                WarningDetail::ChapterHeadingFontFallback {
                    requested_font: hf.to_string(),
                },
            ));
        } else {
            heading_glyphs = Some(FamilyGlyphTracker::new(hf));
        }
    }
    if let DropCapStyle::Typographic {
        font_family: Some(ref dc_font),
        ..
    } = layout.drop_cap
    {
        let dc_trimmed = dc_font.trim();
        if !dc_trimmed.is_empty() && !fonts.has_family(dc_trimmed) {
            out.push(StructuredWarning::from(
                WarningDetail::DropCapFontFallback {
                    requested_font: dc_trimmed.to_string(),
                },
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
            blocks: &[Block],
        ) {
            let mut idx = 0usize;
            while idx < blocks.len() {
                let block = &blocks[idx];
                match block {
                    Block::Paragraph { content, .. }
                    | Block::Heading { content, .. }
                    | Block::Preformatted { content, .. } => self.scan_inlines(content),
                    Block::SceneBreak => {
                        self.uses_scene_break = true;
                    }
                    Block::BlockQuote(inner) => {
                        let mut next = Vec::with_capacity(path_prefix.len() + 1);
                        next.extend_from_slice(path_prefix);
                        next.push(idx);
                        self.scan_blocks(node_id, node_title, &next, inner);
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
                        let (printed, consumed_caption) = spec
                            .unwrap_or(ImageSpec::default_ref())
                            .printed_caption_at(node_id, path_prefix, blocks, idx);
                        match printed {
                            Some(Caption::Text(c)) => self.scan_str(c, false),
                            Some(Caption::Paired(inlines)) => self.scan_inlines(inlines),
                            None => {}
                        }
                        if let Some(s) = spec
                            && s.placement == ImagePlacement::FullPagePlate
                            && let Some(cap) = printed
                        {
                            let plain = cap.plain_text();
                            let (_, overflows) =
                                plate_frame_mm_with_caption(self.layout, s.plate_fit, Some(&plain));
                            if overflows && self.warned_plate_captions.insert(asset_id.clone()) {
                                self.warnings.push(StructuredWarning::from(
                                    WarningDetail::PlateCaptionLong {
                                        asset_id: asset_id.0.clone(),
                                    },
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
                            self.warnings.push(StructuredWarning::from(
                                WarningDetail::SvgIgnoresRasterSettings {
                                    asset_id: asset_id.0.clone(),
                                },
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
        let toc_title = book.toc.effective_title(work.language_for(&book.layout));
        scan.scan_str(toc_title, false);
        if let Some(ref mut hg) = heading_glyphs {
            hg.scan_str(fonts, toc_title);
        }
    }
    if let Some(openings) = &openings {
        // A container continued from an earlier volume has no divider here, so its title prints in
        // the Contents and running heads but never in the heading font.
        let printed_dividers = openings.divider_ids();
        let shows_title = |id| {
            printed_dividers.contains(&id) && divider_artwork(layout, id, prepared_assets).is_none()
        };
        let mut seen_dividers = HashSet::new();
        for node in nodes {
            for &(anc_id, anc) in text.dividers(node.id) {
                if seen_dividers.insert(anc_id) {
                    scan.scan_str(anc, false);
                    if shows_title(anc_id)
                        && let Some(ref mut hg) = heading_glyphs
                    {
                        hg.scan_str(fonts, anc);
                    }
                }
            }
        }
        if layout.include_end_page
            && page_artwork(layout.end_page_asset.as_ref(), prepared_assets).is_none()
        {
            let end_lines = resolve_end_page_lines_for_work(work, book);
            scan.scan_str(&end_lines.title, false);
            if let Some(ref sub) = end_lines.subtitle {
                scan.scan_str(sub, false);
            }
        }
    } else {
        let mut seen_parts = HashSet::new();
        for node in nodes {
            if let Some((anc_id, anc)) = text.running_head_part_title(layout, node)
                && seen_parts.insert(anc_id)
            {
                scan.scan_str(anc, false);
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
    for node in nodes {
        let display_title = text.title(node);
        if openings.is_some() || !text.opens_divider(node) {
            scan.scan_str(display_title, false);
            if let Some(ref mut hg) = heading_glyphs {
                hg.scan_str(fonts, display_title);
            }
        }
        if let Some(label) = text.chapter_label(layout, node) {
            scan.scan_str(&label, false);
            if let Some(ref mut hg) = heading_glyphs {
                hg.scan_str(fonts, &label);
            }
        }
        scan.scan_blocks(node.id, display_title, &[], &node.blocks);
        let has_dc = !matches!(layout.drop_cap, DropCapStyle::None)
            || layout
                .chapter_overrides
                .get(&node.id)
                .and_then(|o| o.drop_cap_asset.as_ref())
                .is_some();
        if has_dc
            && !skipped_cursive_drop_cap
            && super::markup::opening_letter(node, image_overrides)
                .is_some_and(is_cursive_joining_char)
        {
            skipped_cursive_drop_cap = true;
        }
    }
    if scan.uses_scene_break && !text.prints_scene_artwork(layout) {
        scan.scan_str(&layout.scene_break_glyph, false);
    }
    let mut out = scan.warnings;
    if has_body_family && scan.body_alpha_total > 0 && !scan.body_family_covered_any {
        out.push(StructuredWarning::from(WarningDetail::BodyFontNoCoverage {
            font_family: body_family.to_string(),
        }));
    }
    if skipped_cursive_drop_cap {
        out.push(StructuredWarning::from(
            WarningDetail::DropCapCursiveSkipped,
        ));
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
                out.push(StructuredWarning::from(WarningDetail::DrawnSmallCaps {
                    font_family: fam.to_string(),
                }));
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

    let eff_lang = work.language_for(layout).unwrap_or("");
    if !is_rtl_language(eff_lang)
        && layout.text_direction == TextDirection::Ltr
        && scan.rtl_letters >= 50
        && scan.rtl_letters > scan.ltr_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::from(
            WarningDetail::BodyScriptDirectionMismatch {
                rtl_text: true,
                rtl_letters: scan.rtl_letters,
                ltr_letters: scan.ltr_letters,
            },
        ));
    } else if layout.text_direction == TextDirection::Rtl
        && scan.ltr_letters >= 50
        && scan.ltr_letters > scan.rtl_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::from(
            WarningDetail::BodyScriptDirectionMismatch {
                rtl_text: false,
                rtl_letters: scan.rtl_letters,
                ltr_letters: scan.ltr_letters,
            },
        ));
    }

    // Structure, preview, print and the volume settings describe a direction conflict identically.
    out.extend(StructuredWarning::volume_direction_mismatch(eff_lang, book));
    if is_cjk_traditionally_vertical_language(eff_lang)
        && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
        && work.source_page_direction.is_none()
        && layout.page_direction == PageDirection::Ltr
        && layout.text_direction == TextDirection::Ltr
    {
        out.push(StructuredWarning::from(WarningDetail::BookCjkDefaultLtr {
            lang: eff_lang.to_string(),
        }));
    }
    if has_body_family && scan.uses_bold && !fonts.family_has_bold(body_family) {
        out.push(StructuredWarning::from(
            WarningDetail::FontMissingStyleFace {
                font_family: body_family.to_string(),
                italic: false,
            },
        ));
    }
    if has_body_family && scan.uses_italic && !fonts.family_has_italic(body_family) {
        out.push(StructuredWarning::from(
            WarningDetail::FontMissingStyleFace {
                font_family: body_family.to_string(),
                italic: true,
            },
        ));
    }
    if let Some(warning) = heading_glyphs.and_then(FamilyGlyphTracker::into_heading_warning) {
        out.push(warning);
    }
    if let Some(warning) = scan.missing_glyphs.into_warning() {
        out.push(warning);
    }

    out
}
