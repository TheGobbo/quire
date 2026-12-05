use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use base64::Engine as _;
use quick_xml::events::BytesStart;
use zip::ZipArchive;

use quire_core::images::{sanitize_mime_essence, sanitize_mime_type};
use quire_core::importer::ImportError;
use quire_core::importer::postprocess::collapse_ws;
use quire_core::model::{AssetId, AssetStore, Block, Work};

use crate::budget::{
    ImportContentBudget, ImportWarningLog, MAX_EPUB_PATH_BYTES, MAX_FAILED_ASSETS, short_path,
};
use crate::opf::attr_value;
use crate::zip_io::{
    MAX_EPUB_ENTRY_BYTES, ZipBudget, ZipIndex, guess_mime, percent_decode, read_zip_into,
    resolve_path,
};

use super::BlockAlignOrigin;
use super::align::sync_origins;
use super::tags::has_class_token;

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

/// `<figure>` or classic figure wrapper div (whole class tokens only).
pub(super) fn is_figure_container(tag: &str, e: &BytesStart<'_>) -> bool {
    tag == "figure"
        || (tag == "div"
            && has_class_token(e, |t| {
                matches!(
                    t,
                    "figure"
                        | "fig"
                        | "figcenter"
                        | "figleft"
                        | "figright"
                        | "illustration"
                        | "plate"
                )
            }))
}

/// `<figcaption>`, or an element with a `caption` / `figcaption` class inside a figure container.
pub(super) fn is_figure_caption(tag: &str, e: &BytesStart<'_>) -> bool {
    tag == "figcaption" || has_class_token(e, |t| matches!(t, "caption" | "figcaption"))
}

pub(super) struct FigureState {
    pub(super) depth: usize,
    pub(super) section_count: usize,
    pub(super) first_block: usize,
    pub(super) caption: Option<FigureCaption>,
}

pub(super) struct FigureCaption {
    pub(super) depth: usize,
    pub(super) first_block: usize,
    pub(super) end_block: Option<usize>,
}

/// Moves a closed figure's caption paragraphs into its single uncaptioned image.
pub(super) fn attach_figure_caption(
    blocks: &mut Vec<Block>,
    origins: &mut Vec<BlockAlignOrigin>,
    figure: &FigureState,
) {
    let Some(FigureCaption {
        first_block: cap_start,
        end_block: Some(cap_end),
        ..
    }) = figure.caption
    else {
        return;
    };
    if !(figure.first_block <= cap_start && cap_start < cap_end && cap_end <= blocks.len()) {
        return;
    }
    let caption_blocks = &blocks[cap_start..cap_end];
    if !caption_blocks
        .iter()
        .all(|b| matches!(b, Block::Paragraph { .. }))
    {
        return;
    }
    let text = collapse_ws(
        &caption_blocks
            .iter()
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" "),
    );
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

    let rel_cap = (cap_start - figure.first_block)..(cap_end - figure.first_block);
    if count_images(&blocks[figure.first_block..], Some(rel_cap.clone())) != 1 {
        return;
    }
    let mut caption_slot = Some(text);
    if attach_single_image(
        &mut blocks[figure.first_block..],
        Some(rel_cap),
        &mut caption_slot,
    ) {
        sync_origins(blocks, origins);
        blocks.drain(cap_start..cap_end);
        origins.drain(cap_start..cap_end);
    }
}

/// Archive access and import-wide asset bookkeeping for the images of one XHTML file.
pub(super) struct ImageImporter<'a, R> {
    pub(super) source_path: &'a str,
    pub(super) file_dir: &'a str,
    pub(super) archive: &'a mut ZipArchive<R>,
    pub(super) zip_index: &'a ZipIndex,
    pub(super) zip_budget: &'a mut ZipBudget,
    pub(super) manifest_by_path: &'a HashMap<String, String>,
    pub(super) assets: &'a mut AssetStore,
    pub(super) seen_assets: &'a mut HashMap<String, AssetId>,
    pub(super) failed_assets: &'a mut HashSet<String>,
    pub(super) data_uri_seq: &'a mut usize,
    pub(super) linked_image_targets: &'a mut HashMap<AssetId, String>,
}

impl<R: Read + std::io::Seek> ImageImporter<'_, R> {
    /// Appends the image an `<img>` or SVG `<image>` element points at to `blocks`.
    pub(super) fn push_image(
        &mut self,
        e: &BytesStart<'_>,
        active_link_href: Option<&str>,
        content_budget: &mut ImportContentBudget,
        import_warnings: &mut ImportWarningLog,
        blocks: &mut Vec<Block>,
    ) -> Result<(), ImportError> {
        let source_path = self.source_path;
        let raw_src = attr_value(e, "src")
            .or_else(|| attr_value(e, "href"))
            .or_else(|| attr_value(e, "xlink:href"));
        let Some(src) = raw_src else {
            return Ok(());
        };
        let trimmed_src = src.trim();
        let alt = attr_value(e, "alt").unwrap_or_default();

        // Handle inline data:image/...;base64,... URIs directly instead of dropping them.
        if trimmed_src
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
        {
            match decode_data_uri_image(trimmed_src) {
                Some((mime, img_bytes)) => {
                    content_budget.add_blocks(1)?;
                    content_budget.add_text_bytes(alt.len())?;
                    *self.data_uri_seq += 1;
                    let ext = mime_to_ext(&mime);
                    let id_str = format!("embedded/data-image-{:04}.{ext}", *self.data_uri_seq);
                    let asset_id = self.assets.insert(id_str, mime, img_bytes);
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
                    import_warnings.push_with(|| {
                        format!(
                            "{}: unsupported or malformed data: URI image was omitted",
                            short_path(source_path)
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
            import_warnings.push_with(|| {
                format!(
                    "{}: remote image '{}' is not fetched offline and was omitted",
                    short_path(source_path),
                    short_path(trimmed_src)
                )
            });
            return Ok(());
        }

        content_budget
            .add_path_work(self.file_dir.len().saturating_add(trimmed_src.len()).max(1))?;
        if trimmed_src.len() > MAX_EPUB_PATH_BYTES * 4 {
            import_warnings.push_with(|| {
                format!(
                    "{}: missing image '{}' not found in EPUB archive",
                    short_path(source_path),
                    short_path(trimmed_src)
                )
            });
            return Ok(());
        }

        let path = resolve_path(self.file_dir, &percent_decode(trimmed_src));
        if path.len() > MAX_EPUB_PATH_BYTES || self.zip_index.resolve(&path).is_none() {
            import_warnings.push_with(|| {
                format!(
                    "{}: missing image '{}' not found in EPUB archive",
                    short_path(source_path),
                    short_path(&path)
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
            match read_zip_into(
                self.archive,
                self.zip_index,
                &path,
                &mut img_bytes,
                self.zip_budget,
            ) {
                Ok(()) => {}
                Err(ImportError::InvalidArchive(msg))
                    if msg.contains("decompressed size limit") =>
                {
                    return Err(ImportError::InvalidArchive(msg));
                }
                Err(_) => {
                    import_warnings.push_with(|| {
                        format!(
                            "{}: missing image '{}' not found in EPUB archive",
                            short_path(source_path),
                            short_path(&path)
                        )
                    });
                    if self.failed_assets.len() < MAX_FAILED_ASSETS {
                        self.failed_assets.insert(path);
                    }
                    return Ok(());
                }
            }
            let mime = match self.manifest_by_path.get(&path) {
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

fn decode_data_uri_image(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let raw_mime = parts.next()?.trim();
    if !raw_mime
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("image/"))
    {
        return None;
    }
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .ok()?;
        if bytes.is_empty() || bytes.len() > MAX_EPUB_ENTRY_BYTES {
            return None;
        }
        let mime = sanitize_mime_type(raw_mime, &bytes);
        Some((mime, bytes))
    } else if sanitize_mime_essence(raw_mime).as_deref() == Some("image/svg+xml") {
        let decoded = percent_decode(payload);
        if decoded.is_empty() {
            return None;
        }
        Some(("image/svg+xml".to_string(), decoded.into_bytes()))
    } else {
        None
    }
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/svg+xml" => "svg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "bin",
    }
}
