use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::images::sanitize_mime_type;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES, short_path,
};
use quire_core::importer::postprocess::collapse_ws;
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, decode_data_image_uri, decode_data_image_uri_unvalidated,
    decode_xml_bytes, guess_mime, is_xhtml_media_type, mime_to_ext, read_zip_into, resolve_href,
};
use quire_core::model::{AssetId, AssetStore, Block, Inline, Work};

use super::dom::{Dom, NodeId};

/// Maximum distinct corrupt/unreadable archive assets remembered per import.
const MAX_FAILED_ASSETS: usize = 4096;

pub(crate) fn upgrade_lightbox_thumbnails(
    work: &mut Work,
    linked_image_targets: &HashMap<AssetId, String>,
    lightbox_full_images: &HashMap<String, AssetId>,
) {
    if linked_image_targets.is_empty() || lightbox_full_images.is_empty() {
        return;
    }
    let mut area_cache: HashMap<AssetId, Option<u64>> = HashMap::new();
    let mut pixel_area = |id: &AssetId| -> Option<u64> {
        if let Some(&cached) = area_cache.get(id) {
            return cached;
        }
        let area = work.assets.get(id).and_then(|asset| {
            let (w, h) = image::ImageReader::new(Cursor::new(&asset.bytes))
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()?;
            Some(u64::from(w) * u64::from(h))
        });
        area_cache.insert(id.clone(), area);
        area
    };

    let mut upgrade_map: HashMap<AssetId, AssetId> = HashMap::new();
    for (thumb_id, wrapper_path) in linked_image_targets {
        if let Some(full_id) = lightbox_full_images.get(wrapper_path)
            && full_id != thumb_id
            && let (Some(thumb_area), Some(full_area)) = (pixel_area(thumb_id), pixel_area(full_id))
            && full_area > thumb_area
        {
            upgrade_map.insert(thumb_id.clone(), full_id.clone());
        }
    }
    if upgrade_map.is_empty() {
        return;
    }

    fn rewrite_blocks(blocks: &mut [Block], upgrade_map: &HashMap<AssetId, AssetId>) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    if let Some(better) = upgrade_map.get(asset_id) {
                        *asset_id = better.clone();
                    }
                }
                Block::BlockQuote(inner) => rewrite_blocks(inner, upgrade_map),
                _ => {}
            }
        }
    }

    for node in &mut work.tree {
        if node.title.starts_with("Image Wrapper:") {
            continue;
        }
        rewrite_blocks(&mut node.blocks, &upgrade_map);
    }
}

/// Formats figure caption blocks (paragraphs or O'Reilly `<h6>` captions) into caption text,
/// preserving explicit line breaks (`<br>` and `white-space: pre-line`/`pre-wrap`) as `\n`.
pub(super) fn format_caption_blocks(caption_blocks: &[Block]) -> String {
    fn collect_lines(inlines: &[Inline], lines: &mut Vec<String>) {
        for inline in inlines {
            match inline {
                Inline::LineBreak => lines.push(String::new()),
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    collect_lines(children, lines);
                }
                Inline::Footnote(children) => {
                    if let Some(cur) = lines.last_mut() {
                        cur.push_str(" [");
                        for c in children {
                            c.plain_text(cur);
                        }
                        cur.push(']');
                    }
                }
                other => {
                    if let Some(cur) = lines.last_mut() {
                        other.plain_text(cur);
                    }
                }
            }
        }
    }

    let mut out_lines: Vec<String> = Vec::new();
    for block in caption_blocks {
        let content = match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => content,
            _ => continue,
        };
        let mut block_lines = vec![String::new()];
        collect_lines(content, &mut block_lines);
        for line in block_lines {
            let cleaned = collapse_ws(&line);
            if !cleaned.is_empty() {
                out_lines.push(cleaned);
            }
        }
    }
    out_lines.join("\n")
}

/// Moves a closed figure's caption paragraphs or `<h6>` captions into its single uncaptioned image.
///
/// The figure's blocks start at `first_block`; its caption's blocks are `caption`.
pub(super) fn attach_figure_caption<T>(
    blocks: &mut Vec<Block>,
    origins: &mut Vec<T>,
    first_block: usize,
    caption: std::ops::Range<usize>,
) {
    let (cap_start, cap_end) = (caption.start, caption.end);
    if !(first_block <= cap_start && cap_start < cap_end && cap_end <= blocks.len()) {
        return;
    }
    let caption_blocks = &blocks[cap_start..cap_end];
    if !caption_blocks
        .iter()
        .all(|b| matches!(b, Block::Paragraph { .. } | Block::Heading { level: 6, .. }))
    {
        return;
    }
    let text = format_caption_blocks(caption_blocks);
    if text.is_empty() {
        return;
    }
    // Locate a single image inside the figure (including one nested inside a blockquote).
    fn count_images(blocks: &[Block], skip: Option<std::ops::Range<usize>>) -> usize {
        let mut n = 0usize;
        for (i, b) in blocks.iter().enumerate() {
            if skip.as_ref().is_some_and(|r| r.contains(&i)) {
                continue;
            }
            match b {
                Block::Image { .. } => n += 1,
                Block::BlockQuote(inner) => n += count_images(inner, None),
                _ => {}
            }
        }
        n
    }
    fn attach_single_image(
        blocks: &mut [Block],
        skip: Option<std::ops::Range<usize>>,
        caption_text: &mut Option<String>,
    ) -> bool {
        for (i, b) in blocks.iter_mut().enumerate() {
            if skip.as_ref().is_some_and(|r| r.contains(&i)) {
                continue;
            }
            match b {
                Block::Image { caption, .. } => {
                    if caption.is_none() {
                        *caption = caption_text.take();
                        return true;
                    }
                    return false;
                }
                Block::BlockQuote(inner) => {
                    if attach_single_image(inner, None, caption_text) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    let rel_cap = (cap_start - first_block)..(cap_end - first_block);
    if count_images(&blocks[first_block..], Some(rel_cap.clone())) != 1 {
        return;
    }
    let mut caption_slot = Some(text);
    if attach_single_image(&mut blocks[first_block..], Some(rel_cap), &mut caption_slot) {
        debug_assert_eq!(blocks.len(), origins.len());
        blocks.drain(cap_start..cap_end);
        origins.drain(cap_start..cap_end);
    }
}

/// Concrete image source pinned to `&'a mut (dyn ReadSeek + 'a)` so `EpubImporter` (both
/// in-memory slices and disk-backed `BufReader<File>`) and `HtmlImporter` share one
/// monomorphisation of lowering and `ImageImporter` (`L8`).
pub(crate) enum ImageSource<'b, 'a> {
    Zip {
        archive: &'b mut ZipArchive<&'a mut (dyn quire_core::importer::ReadSeek + 'a)>,
        zip_index: &'b ZipIndex,
        zip_budget: &'b mut ZipBudget,
        manifest_by_path: &'b HashMap<String, String>,
    },
    Standalone,
}

/// Archive/standalone image access and import-wide asset bookkeeping for one XHTML/HTML file.
pub(super) struct ImageImporter<'b, 'a> {
    pub(super) source_path: &'b str,
    pub(super) file_dir: &'b str,
    pub(super) source: ImageSource<'b, 'a>,
    pub(super) assets: &'b mut AssetStore,
    pub(super) seen_assets: &'b mut HashMap<String, AssetId>,
    pub(super) failed_assets: &'b mut HashSet<String>,
    pub(super) data_uri_seq: &'b mut usize,
    pub(super) linked_image_targets: &'b mut HashMap<AssetId, String>,
}

impl ImageImporter<'_, '_> {
    /// Reads and decodes a sibling XHTML/HTML archive member strictly within `zip_budget` for
    /// cross-file note resolution. `charged`: an earlier read charged its bytes, so this one
    /// does not. Returns `Ok(None)` for non-ZIP imports, missing entries, or non-XHTML/HTML
    /// media types.
    pub(super) fn read_archive_xhtml(
        &mut self,
        normalized_path: &str,
        charged: bool,
        import_warnings: &mut ImportWarningLog,
    ) -> Result<Option<String>, ImportError> {
        let ImageSource::Zip {
            archive,
            zip_index,
            zip_budget,
            manifest_by_path,
        } = &mut self.source
        else {
            return Ok(None);
        };
        if zip_index.resolve(normalized_path).is_none() {
            return Ok(None);
        }
        let is_xhtml = manifest_by_path
            .get(normalized_path)
            .map(|mt| is_xhtml_media_type(mt))
            .unwrap_or_else(|| {
                let lower = normalized_path.to_ascii_lowercase();
                lower.ends_with(".xhtml")
                    || lower.ends_with(".html")
                    || lower.ends_with(".htm")
                    || lower.ends_with(".xml")
            });
        if !is_xhtml {
            return Ok(None);
        }
        let mut raw = Vec::new();
        let mut spare = ZipBudget::new();
        let budget = if charged {
            &mut spare
        } else {
            &mut **zip_budget
        };
        read_zip_into(archive, zip_index, normalized_path, &mut raw, budget)?;
        Ok(Some(decode_xml_bytes(
            &raw,
            normalized_path,
            import_warnings,
        )))
    }

    /// Appends the image an `<img>` or SVG `<image>` element points at to `blocks`.
    pub(super) fn push_image(
        &mut self,
        dom: &Dom,
        n: NodeId,
        active_link_href: Option<&str>,
        content_budget: &mut ImportContentBudget,
        import_warnings: &mut ImportWarningLog,
        blocks: &mut Vec<Block>,
    ) -> Result<(), ImportError> {
        let source_path = self.source_path;
        let raw_src = dom
            .attr(n, "src")
            .or_else(|| dom.attr(n, "href"))
            .or_else(|| dom.attr(n, "xlink:href"));
        let Some(src) = raw_src else {
            return Ok(());
        };
        let trimmed_src = src.trim();
        let alt = dom.attr(n, "alt").unwrap_or_default().to_string();

        // Handle inline data:image/...;base64,... URIs directly instead of dropping them.
        if trimmed_src
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
        {
            let decoded = match &self.source {
                ImageSource::Zip { .. } => {
                    decode_data_image_uri_unvalidated(trimmed_src).map(|(m, b)| (m, b, None))
                }
                ImageSource::Standalone => {
                    decode_data_image_uri(trimmed_src).map(|(m, b, dims)| (m, b, Some(dims)))
                }
            };
            match decoded {
                Some((mime, img_bytes, maybe_dims)) => {
                    content_budget.add_blocks(1)?;
                    content_budget.add_text_bytes(alt.len())?;
                    *self.data_uri_seq += 1;
                    let ext = mime_to_ext(&mime);
                    let id_str = format!("embedded/data-image-{:04}.{ext}", *self.data_uri_seq);
                    let asset_id = match maybe_dims {
                        Some(dims)
                            if matches!(
                                dims,
                                quire_core::images::ImageIntrinsicDims::Svg { .. }
                            ) || dims.check_pixels().is_err() =>
                        {
                            self.assets
                                .insert_with_dims(id_str, mime, img_bytes, Ok(dims))
                        }
                        _ => self.assets.insert(id_str, mime, img_bytes),
                    };
                    if let Some(link) = active_link_href {
                        self.linked_image_targets
                            .insert(asset_id.clone(), link.to_string());
                    }
                    blocks.push(Block::Image {
                        asset_id,
                        alt,
                        caption: None,
                    });
                }
                None => {
                    import_warnings.push_structured_with(|| {
                        StructuredWarning::import_malformed_data_image(
                            short_path(source_path).into_owned(),
                        )
                    });
                }
            }
            return Ok(());
        }

        // Warn explicitly on external remote URLs rather than dropping silently.
        if trimmed_src
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
            || trimmed_src
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        {
            import_warnings.push_structured_with(|| {
                StructuredWarning::import_remote_image_omitted(
                    short_path(source_path).into_owned(),
                    short_path(trimmed_src).into_owned(),
                )
            });
            return Ok(());
        }

        // Standalone HTML never reads relative paths from host disk (strict L4/L5 parity).
        let ImageSource::Zip {
            archive,
            zip_index,
            zip_budget,
            manifest_by_path,
        } = &mut self.source
        else {
            import_warnings.push_structured_with(|| {
                StructuredWarning::import_missing_image(
                    short_path(source_path).into_owned(),
                    short_path(trimmed_src).into_owned(),
                    false,
                )
            });
            return Ok(());
        };

        content_budget
            .add_path_work(self.file_dir.len().saturating_add(trimmed_src.len()).max(1))?;
        if trimmed_src.len() > MAX_IMPORT_PATH_BYTES * 4 {
            import_warnings.push_structured_with(|| {
                StructuredWarning::import_missing_image(
                    short_path(source_path).into_owned(),
                    short_path(trimmed_src).into_owned(),
                    true,
                )
            });
            return Ok(());
        }

        let path = resolve_href(self.file_dir, trimmed_src);
        if path.len() > MAX_IMPORT_PATH_BYTES || zip_index.resolve(&path).is_none() {
            import_warnings.push_structured_with(|| {
                StructuredWarning::import_missing_image(
                    short_path(source_path).into_owned(),
                    short_path(&path).into_owned(),
                    true,
                )
            });
            return Ok(());
        }

        if self.failed_assets.contains(&path) {
            return Ok(());
        }

        let asset_id = if let Some(existing) = self.seen_assets.get(&path) {
            existing.clone()
        } else {
            let mut img_bytes = Vec::new();
            match read_zip_into(archive, zip_index, &path, &mut img_bytes, zip_budget) {
                Ok(()) => {}
                Err(err @ ImportError::SizeLimit(_)) => return Err(err),
                Err(_) => {
                    import_warnings.push_structured_with(|| {
                        StructuredWarning::import_missing_image(
                            short_path(source_path).into_owned(),
                            short_path(&path).into_owned(),
                            true,
                        )
                    });
                    if self.failed_assets.len() < MAX_FAILED_ASSETS {
                        self.failed_assets.insert(path);
                    }
                    return Ok(());
                }
            }
            let mime = match manifest_by_path.get(&path) {
                Some(mt) => sanitize_mime_type(mt, &img_bytes),
                None => {
                    let sniffed = sanitize_mime_type("", &img_bytes);
                    if sniffed != "application/octet-stream" {
                        sniffed
                    } else {
                        sanitize_mime_type(guess_mime(&path), &img_bytes)
                    }
                }
            };
            let id = self.assets.insert(path.clone(), mime, img_bytes);
            self.seen_assets.insert(path, id.clone());
            id
        };

        content_budget.add_blocks(1)?;
        content_budget.add_text_bytes(alt.len().saturating_add(asset_id.0.len()))?;
        if let Some(link) = active_link_href {
            self.linked_image_targets
                .insert(asset_id.clone(), link.to_string());
        }
        blocks.push(Block::Image {
            asset_id,
            alt,
            caption: None,
        });
        Ok(())
    }
}
