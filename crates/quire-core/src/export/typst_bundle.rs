//! Self-contained Typst source bundle `.zip` exporter (`RFC §2.4`, `OD-8`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::images::ImageRole;
use crate::model::{
    AssetId, AssetStore, Block, DropCapStyle, ImagePlacement, LiteraryNode, PhysicalBook, Project,
    QUIRE_VERSION, Work,
};
use crate::typeset::{
    FontRegistry, collect_book_needed_assets, collect_cjk_ext_b_chars,
    generate_typst_source_with_options, prepare_virtual_assets_with_prefix,
    resolve_font_list_families, volume_zero_heading_tracking,
};

use super::{
    BoundedZipWriter, ExportManuscriptArgs, ExportManuscriptFormat, ManuscriptExportResult,
    is_already_compressed_mime, resolve_target_volume, sanitize_font_zip_member_name,
};

/// Bundled SIL OFL 1.1 license text for Liberation Serif (`web/public/fonts/LICENSE.txt`).
const LIBERATION_LICENSE_TXT: &str = include_str!("../../../../web/public/fonts/LICENSE.txt");

/// Exact Typst engine version pinned in workspace `Cargo.toml`.
pub const PINNED_TYPST_VERSION: &str = "0.15.1";

/// Font selection output supplied by `QuireSession::select_export_fonts` for a Typst bundle.
pub(crate) struct TypstBundleFonts {
    pub(crate) fonts: AssetStore,
    pub(crate) warnings: Vec<StructuredWarning>,
    pub(crate) bundled_liberation_serif: bool,
    pub(crate) skipped_families: Vec<(String, &'static str)>,
}

/// Prepared volume data computed before selecting fonts so the font selector knows the exact
/// initial archive byte footprint and referenced font families.
pub(crate) struct PreparedTypstVolume {
    pub(crate) volume_title: String,
    pub(crate) trim_width_mm: f64,
    pub(crate) trim_height_mm: f64,
    pub(crate) main_typ: String,
    pub(crate) assets: BTreeMap<String, Vec<u8>>,
    pub(crate) ref_families: HashSet<String>,
    pub(crate) ref_families_display: Vec<String>,
    pub(crate) warnings: Vec<StructuredWarning>,
    pub(crate) initial_bytes: usize,
}

fn collect_bundle_asset_warnings(
    work: &Work,
    project: &Project,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<StructuredWarning> {
    let layout = &book.layout;
    let mut out = Vec::new();
    if let Some(ref orn_id) = layout.chapter_heading_ornament_asset
        && let Some(reason) = bad_assets.get(orn_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::ChapterHeadingOrnament,
            orn_id.0.clone(),
            None,
            None,
            reason,
        ));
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
    for page in &layout.added_pages {
        if let Some(ref aid) = page.asset_id
            && let Some(reason) = bad_assets.get(aid)
        {
            out.push(StructuredWarning::unreadable_layout_asset(
                ImageRole::AddedPage,
                aid.0.clone(),
                None,
                None,
                reason,
            ));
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

    struct BundleAssetScanner<'a> {
        work: &'a Work,
        project: &'a Project,
        bad_assets: &'a HashMap<AssetId, String>,
        warned_bad: HashSet<AssetId>,
        warned_missing: HashSet<AssetId>,
        out: Vec<StructuredWarning>,
    }

    impl BundleAssetScanner<'_> {
        fn scan_blocks(&mut self, node_title: &str, blocks: &[Block]) {
            for blk in blocks {
                match blk {
                    Block::BlockQuote(inner) => self.scan_blocks(node_title, inner),
                    Block::Image { asset_id, .. } => {
                        let hidden = self
                            .project
                            .image_overrides
                            .get(asset_id)
                            .is_some_and(|s| s.placement == ImagePlacement::Hidden);
                        if hidden {
                            continue;
                        }
                        if let Some(reason) = self.bad_assets.get(asset_id) {
                            if self.warned_bad.insert(asset_id.clone()) {
                                self.out.push(StructuredWarning::unreadable_image(
                                    asset_id.0.clone(),
                                    node_title.to_string(),
                                    reason,
                                ));
                            }
                        } else if self.work.assets.get(asset_id).is_none()
                            && self.project.custom_assets.get(asset_id).is_none()
                            && self.warned_missing.insert(asset_id.clone())
                        {
                            self.out.push(StructuredWarning::export_image_omitted(
                                asset_id.0.clone(),
                                "asset missing from manuscript",
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }

        fn walk_node(&mut self, node: &LiteraryNode) {
            self.scan_blocks(&node.title, &node.blocks);
            for child in &node.children {
                self.walk_node(child);
            }
        }
    }

    let mut scanner = BundleAssetScanner {
        work,
        project,
        bad_assets,
        warned_bad: HashSet::new(),
        warned_missing: HashSet::new(),
        out,
    };
    for node in nodes {
        scanner.walk_node(node);
    }
    scanner.out
}

/// Prepares `main.typ`, prepared print `assets/*`, and the exact set of referenced font families
/// emitted into `main.typ` for one physical volume.
pub(crate) fn prepare_typst_volume(
    project: &Project,
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
) -> Result<PreparedTypstVolume, SessionError> {
    let node_map = work.node_map();
    let expanded_ids = Work::expand_node_ids_with_map(&book.node_ids, &node_map)
        .unwrap_or_else(|_| book.node_ids.clone());
    let mut nodes: Vec<&LiteraryNode> = Vec::with_capacity(expanded_ids.len());
    for id in expanded_ids {
        if let Some(&node) = node_map.get(&id) {
            nodes.push(node);
        }
    }

    let needed_assets = collect_book_needed_assets(book, &nodes);
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_with_prefix(
        &work.assets,
        &project.custom_assets,
        &project.image_overrides,
        &book.layout,
        Some(&needed_assets),
        "assets/",
    );
    let warnings = collect_bundle_asset_warnings(work, project, book, &nodes, &bad_assets);

    let continued_containers = project
        .containers_continued_all()
        .remove(&book.id)
        .unwrap_or_default();
    let zero_heading_tracking = volume_zero_heading_tracking(work, book);
    let main_typ = generate_typst_source_with_options(
        work,
        book,
        &nodes,
        &prepared_assets,
        &project.image_overrides,
        true,
        Some(fonts),
        &continued_containers,
        zero_heading_tracking,
    );

    // Move prepared asset buffers directly into deterministic key order without cloning bytes.
    let assets_sorted: BTreeMap<String, Vec<u8>> = virtual_files.into_iter().collect();

    // Collect every font family actually emitted into `main.typ` (body, heading, drop cap, plus
    // script / CJK Ext-B / DejaVu fallbacks).
    let ext_b_chars = collect_cjk_ext_b_chars(&nodes);
    let eff_lang = work.effective_language();
    let mut ref_families: HashSet<String> = HashSet::new();
    let mut ref_families_display: Vec<String> = Vec::new();
    let mut record_family = |fam: String| {
        if ref_families.insert(fam.to_lowercase()) {
            ref_families_display.push(fam);
        }
    };
    for fam in resolve_font_list_families(
        &[book.layout.font_family.as_str()],
        eff_lang,
        Some(fonts),
        &ext_b_chars,
    ) {
        record_family(fam);
    }
    if let Some(ref hf) = book.layout.chapter_heading_font
        && !hf.trim().is_empty()
    {
        for fam in resolve_font_list_families(
            &[hf.as_str(), book.layout.font_family.as_str()],
            eff_lang,
            Some(fonts),
            &ext_b_chars,
        ) {
            record_family(fam);
        }
    }
    if let DropCapStyle::Typographic {
        font_family: Some(ref dc),
        ..
    } = book.layout.drop_cap
        && !dc.trim().is_empty()
    {
        for fam in resolve_font_list_families(
            &[dc.as_str(), book.layout.font_family.as_str()],
            eff_lang,
            Some(fonts),
            &ext_b_chars,
        ) {
            record_family(fam);
        }
    }

    let volume_title = if let Some(sub) = book
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && project.volumes.len() > 1
    {
        format!("{}: {sub}", book.title)
    } else {
        book.title.clone()
    };

    let assets_bytes: usize = assets_sorted.values().map(Vec::len).sum();
    let initial_bytes = main_typ
        .len()
        .saturating_add(assets_bytes)
        .saturating_add(LIBERATION_LICENSE_TXT.len())
        .saturating_add(4096);

    Ok(PreparedTypstVolume {
        volume_title,
        trim_width_mm: book.layout.trim_width_mm,
        trim_height_mm: book.layout.trim_height_mm,
        main_typ,
        assets: assets_sorted,
        ref_families,
        ref_families_display,
        warnings,
        initial_bytes,
    })
}

fn build_readme_txt(
    prepared: &PreparedTypstVolume,
    font_filenames: &[String],
    bundled_liberation: bool,
    skipped_families: &[(String, &'static str)],
) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str("Quire Self-Contained Typst Source Bundle\n");
    out.push_str("========================================\n\n");
    let _ = writeln!(out, "Quire version: {QUIRE_VERSION}");
    let _ = writeln!(out, "Typst version: {PINNED_TYPST_VERSION}");
    let _ = writeln!(out, "Volume: {}", prepared.volume_title);
    let _ = writeln!(
        out,
        "Trim size: {:.1} x {:.1} mm\n",
        prepared.trim_width_mm, prepared.trim_height_mm
    );
    out.push_str("Compile command:\n");
    out.push_str("  typst compile --font-path ./fonts main.typ book.pdf\n\n");
    out.push_str("Bundled fonts:\n");
    if font_filenames.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for fname in font_filenames {
            let _ = writeln!(out, "  - fonts/{fname}");
        }
    }
    if bundled_liberation {
        out.push_str("  - fonts/LICENSE-Liberation.txt (SIL Open Font License 1.1)\n");
    }
    if !skipped_families.is_empty() {
        out.push_str("\nFonts not bundled (supply locally via --font-path):\n");
        for (family, reason) in skipped_families {
            let _ = writeln!(out, "  - {family} ({reason})");
        }
    }
    out
}

/// Packages a prepared Typst volume and its selected fonts into a bounded `.zip` archive.
pub(crate) fn pack_typst_bundle(
    prepared: PreparedTypstVolume,
    selected_fonts: TypstBundleFonts,
) -> Result<ManuscriptExportResult, SessionError> {
    let mut zip = BoundedZipWriter::with_limit(MAX_ARCHIVE_TOTAL_BYTES);

    let mut used_font_names: HashSet<String> = HashSet::new();
    let mut font_entries: Vec<(String, &[u8])> = Vec::with_capacity(selected_fonts.fonts.len());
    for (idx, (id, asset)) in selected_fonts.fonts.items.iter().enumerate() {
        let base = sanitize_font_zip_member_name(&id.0, idx + 1, &asset.bytes);
        let unique = disambiguate_name(&base, &mut used_font_names);
        font_entries.push((unique, asset.bytes.as_slice()));
    }
    font_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let font_names: Vec<String> = font_entries.iter().map(|(n, _)| n.clone()).collect();
    let readme = build_readme_txt(
        &prepared,
        &font_names,
        selected_fonts.bundled_liberation_serif,
        &selected_fonts.skipped_families,
    );

    zip.write_deflated("main.typ", prepared.main_typ.as_bytes())?;
    zip.write_deflated("README.txt", readme.as_bytes())?;
    for (rel_path, data) in &prepared.assets {
        let mime_guess = if rel_path.ends_with(".svg") {
            "image/svg+xml"
        } else {
            "image/png"
        };
        if is_already_compressed_mime(mime_guess) {
            zip.write_stored(rel_path, data)?;
        } else {
            zip.write_deflated(rel_path, data)?;
        }
    }
    for (fname, data) in &font_entries {
        let path = format!("fonts/{fname}");
        zip.write_deflated(&path, data)?;
    }
    if selected_fonts.bundled_liberation_serif {
        zip.write_deflated(
            "fonts/LICENSE-Liberation.txt",
            LIBERATION_LICENSE_TXT.as_bytes(),
        )?;
    }

    let bytes = zip.finish()?;
    let mut structured_warnings = prepared.warnings;
    structured_warnings.extend(selected_fonts.warnings);
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    Ok(ManuscriptExportResult {
        format: ExportManuscriptFormat::TypstBundle,
        bytes,
        filename_ext: "zip".to_string(),
        mime_type: "application/zip".to_string(),
        hidden_images_omitted: 0,
        warnings,
        structured_warnings,
    })
}

fn disambiguate_name(base: &str, used: &mut HashSet<String>) -> String {
    let lower = base.to_ascii_lowercase();
    if used.insert(lower) {
        return base.to_string();
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (base, None),
    };
    for suffix in 2..=10_000 {
        let candidate = match ext {
            Some(e) => format!("{stem}_{suffix}.{e}"),
            None => format!("{stem}_{suffix}"),
        };
        if used.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
    base.to_string()
}

/// Validates target volume for `TypstBundle` export (returns `UnsupportedForPdf` on PDF projects).
pub(crate) fn resolve_typst_volume<'a>(
    project: &'a Project,
    args: &ExportManuscriptArgs,
) -> Result<(&'a Work, &'a PhysicalBook), SessionError> {
    let work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("export_manuscript"))?;
    let book = resolve_target_volume(project, args.volume_id)?;
    Ok((work, book))
}
