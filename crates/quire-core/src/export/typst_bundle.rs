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
    collect_volume_fallback_families, font_family_names, generate_typst_source_with_options,
    prepare_virtual_assets_with_prefix, resolve_font_list_families, volume_zero_heading_tracking,
};

use super::{
    BoundedZipWriter, ExportManuscriptArgs, ExportManuscriptFormat, ManuscriptExportResult,
    is_already_compressed_mime, resolve_target_volume, sanitize_font_zip_member_name,
};

/// Bundled SIL OFL 1.1 license text for Liberation Serif (`web/public/fonts/LICENSE.txt`).
const LIBERATION_LICENSE_TXT: &str = include_str!("../../../../web/public/fonts/LICENSE.txt");

/// Bitstream Vera / DejaVu Fonts license text bundled whenever DejaVu fonts are packaged (`R2-29`).
const DEJAVU_LICENSE_TXT: &str = "\
DejaVu Fonts License (Bitstream Vera Fonts License + Public Domain additions)
Source: https://dejavu-fonts.github.io/

Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved.
Bitstream Vera is a trademark of Bitstream, Inc.
DejaVu changes are in public domain.

Permission is hereby granted, free of charge, to any person obtaining a copy
of the fonts accompanying this license (\"Fonts\") and associated
documentation files (the \"Font Software\"), to reproduce and distribute the
Font Software, including without limitation the rights to use, copy, merge,
publish, distribute, and/or sell copies of the Font Software, and to permit
persons to whom the Font Software is furnished to do so, subject to the
following conditions:

The above copyright and trademark notices and this permission notice shall
be included in all copies of one or more of the Font Software typefaces.

The Font Software may be modified, altered, or added to, and in particular
the designs of glyphs or characters in the Fonts may be modified and
additional glyphs or characters may be added to the Fonts, only if the fonts
are renamed to names not containing either the words \"Bitstream\" or the word
\"Vera\".

This License becomes null and void to the extent applicable to Fonts or Font
Software that has been modified and is distributed under the \"Bitstream
Vera\" names.

The Font Software may be sold as part of a larger software package but no
copy of one or more of the Font Software typefaces may be sold by itself.

THE FONT SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS
OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF COPYRIGHT, PATENT,
TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL BITSTREAM OR THE GNOME
FOUNDATION BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, INCLUDING
ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL DAMAGES,
WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF
THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM OTHER DEALINGS IN THE
FONT SOFTWARE.

Except as contained in this notice, the names of Gnome, the Gnome
Foundation, and Bitstream Inc., shall not be used in advertising or
otherwise to promote the sale, use or other dealings in this Font Software
without prior written authorization from the Gnome Foundation or Bitstream
Inc., respectively. For further information, contact: fonts at gnome dot org.
";

/// SIL Open Font License 1.1 text bundled whenever Google Noto fonts are packaged (`R2-29`).
const NOTO_LICENSE_TXT: &str = "\
Google Noto Fonts License
Copyright (c) 2010-2024 Google LLC. All Rights Reserved.
Source: https://github.com/notofonts

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
https://openfontlicense.org/

-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
\"Font Software\" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

\"Reserved Font Name\" refers to any names specified as such after the
copyright statement(s).

\"Original Version\" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

\"Modified Version\" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

\"Author\" refers to any designer, engineer, programmer, technical writer
or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the Copyright
Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
";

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
    let body_base_families = resolve_font_list_families(
        &[book.layout.font_family.as_str()],
        eff_lang,
        Some(fonts),
        &ext_b_chars,
    );
    let extra_script_fallbacks =
        collect_volume_fallback_families(work, book, &nodes, fonts, &body_base_families);
    for fam in body_base_families {
        record_family(fam);
    }
    for fam in extra_script_fallbacks {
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
        .saturating_add(DEJAVU_LICENSE_TXT.len())
        .saturating_add(NOTO_LICENSE_TXT.len())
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
    license_entries: &[(&str, &str)],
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
    if !license_entries.is_empty() {
        out.push_str("\nBundled font licenses:\n");
        for (fname, label) in license_entries {
            let _ = writeln!(out, "  - fonts/{fname} ({label})");
        }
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

    let mut has_liberation = selected_fonts.bundled_liberation_serif;
    let mut has_dejavu = false;
    let mut has_noto = false;
    for (fname, data) in &font_entries {
        let low_name = fname.to_ascii_lowercase();
        let fams = font_family_names(data);
        let matches_token = |tok: &str| {
            low_name.contains(tok) || fams.iter().any(|f| f.to_ascii_lowercase().contains(tok))
        };
        if matches_token("liberation") {
            has_liberation = true;
        }
        if matches_token("dejavu") {
            has_dejavu = true;
        }
        if matches_token("noto") {
            has_noto = true;
        }
    }

    let mut license_files: Vec<(&str, &str, &str)> = Vec::new();
    if has_liberation {
        license_files.push((
            "LICENSE-Liberation.txt",
            "SIL Open Font License 1.1",
            LIBERATION_LICENSE_TXT,
        ));
    }
    if has_dejavu {
        license_files.push((
            "LICENSE-DejaVu.txt",
            "Bitstream Vera / DejaVu Fonts License",
            DEJAVU_LICENSE_TXT,
        ));
    }
    if has_noto {
        license_files.push((
            "LICENSE-Noto.txt",
            "SIL Open Font License 1.1 (Noto Fonts)",
            NOTO_LICENSE_TXT,
        ));
    }
    let license_summary: Vec<(&str, &str)> =
        license_files.iter().map(|&(n, l, _)| (n, l)).collect();

    let font_names: Vec<String> = font_entries.iter().map(|(n, _)| n.clone()).collect();
    let readme = build_readme_txt(
        &prepared,
        &font_names,
        &license_summary,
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
    for (fname, _, body) in &license_files {
        let path = format!("fonts/{fname}");
        zip.write_deflated(&path, body.as_bytes())?;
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
