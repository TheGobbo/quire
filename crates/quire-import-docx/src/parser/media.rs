use std::collections::BTreeSet;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::images::{
    ImageRejection, MAX_IMAGE_ASSET_BYTES, probe_image_intrinsic_dims, sanitize_mime_type,
};
use quire_core::importer::budget::{format_bounded_display, short_path};
use quire_core::importer::postprocess::collapse_ws;
use quire_core::importer::zip_io::{guess_mime, read_zip_into};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{AssetId, Block};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::DocxParseContext;
use crate::opc::{RelTarget, attr_value, local_name, rel_id, skip_subtree};

pub(super) enum CachedMedia {
    Loaded(AssetId),
    Unsupported(String),
    /// The file is missing or no picture. Every picture that names it gets the warning.
    Failed(StructuredWarning),
}

/// The pictures left out because the book cannot show their formats.
#[derive(Debug, Default)]
pub(crate) struct UnsupportedMedia {
    pub(crate) count: usize,
    pub(crate) formats: BTreeSet<String>,
}

impl UnsupportedMedia {
    fn record(&mut self, format: String) {
        self.count = self.count.saturating_add(1);
        self.formats.insert(format);
    }

    pub(super) fn merge_from(&mut self, other: Self) {
        self.count = self.count.saturating_add(other.count);
        self.formats.extend(other.formats);
    }
}

impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
    /// Warns about a picture whose tags name no relationship. Its alt text names it, or else its tag.
    fn warn_picture_without_rel(&mut self, alt: &str, tag: &str) {
        let alt = collapse_ws(alt);
        let name = if alt.is_empty() { tag } else { &alt };
        let (path_s, name_s) = (short_path(self.part_path), short_path(name));
        self.picture_warnings().push_structured_with(|| {
            StructuredWarning::import_missing_image(path_s.into_owned(), name_s.into_owned(), false)
        });
    }

    /// Keeps `warning` for every picture that names the file at `target_path`, and gives it for
    /// this one if `emit_warnings` is set.
    fn fail_media(
        &mut self,
        target_path: String,
        warning: StructuredWarning,
        emit_warnings: bool,
    ) -> Option<Block> {
        if emit_warnings {
            self.picture_warnings()
                .push_structured_with(|| warning.clone());
        }
        self.media_cache
            .insert(target_path, CachedMedia::Failed(warning));
        None
    }

    fn resolve_image_rel(
        &mut self,
        rel_id: &str,
        alt: String,
        is_floating: bool,
    ) -> Result<Option<Block>, ImportError> {
        self.resolve_image_rel_with_warnings(rel_id, alt, is_floating, true)
    }

    fn resolve_image_rel_with_warnings(
        &mut self,
        rel_id: &str,
        alt: String,
        is_floating: bool,
        emit_warnings: bool,
    ) -> Result<Option<Block>, ImportError> {
        let Some(rel) = self.rels.by_id.get(rel_id) else {
            if emit_warnings {
                let path_s = short_path(self.part_path).into_owned();
                let id_s = short_path(rel_id).into_owned();
                self.picture_warnings().push_structured_with(|| {
                    StructuredWarning::import_missing_image(path_s, id_s, false)
                });
            }
            return Ok(None);
        };
        let target_path = match &rel.target {
            RelTarget::External(url) => {
                if emit_warnings {
                    let path_s = short_path(self.part_path).into_owned();
                    let url_s = short_path(url).into_owned();
                    self.picture_warnings().push_structured_with(|| {
                        StructuredWarning::from(WarningDetail::ImportRemoteImageOmitted {
                            path: path_s,
                            url: url_s,
                        })
                    });
                }
                return Ok(None);
            }
            RelTarget::Internal(raw) => match self.rels.resolve_internal_target(raw) {
                Ok(path) => path,
                Err(_) => {
                    if emit_warnings {
                        let path_s = short_path(self.part_path).into_owned();
                        let clean_raw: String =
                            raw.chars().filter(|c| !c.is_control()).take(160).collect();
                        let raw_s = if clean_raw.is_empty() {
                            rel_id.to_string()
                        } else {
                            short_path(&clean_raw).into_owned()
                        };
                        let low = raw_s.to_ascii_lowercase();
                        if low.starts_with("http://") || low.starts_with("https://") {
                            self.picture_warnings().push_structured_with(|| {
                                StructuredWarning::from(WarningDetail::ImportRemoteImageOmitted {
                                    path: path_s,
                                    url: raw_s,
                                })
                            });
                        } else {
                            self.picture_warnings().push_structured_with(|| {
                                StructuredWarning::import_missing_image(path_s, raw_s, false)
                            });
                        }
                    }
                    return Ok(None);
                }
            },
        };

        if let Some(cached) = self.media_cache.get(&target_path) {
            return match cached {
                CachedMedia::Loaded(aid) => {
                    if is_floating {
                        self.stats.floating_images_inlined =
                            self.stats.floating_images_inlined.saturating_add(1);
                    }
                    Ok(Some(Block::Image {
                        asset_id: aid.clone(),
                        alt,
                        caption: None,
                    }))
                }
                CachedMedia::Unsupported(fmt) => {
                    if emit_warnings {
                        let fmt = fmt.clone();
                        self.unsupported_media().record(fmt);
                    }
                    Ok(None)
                }
                CachedMedia::Failed(warning) => {
                    if emit_warnings {
                        let warning = warning.clone();
                        self.picture_warnings().push_structured_with(|| warning);
                    }
                    Ok(None)
                }
            };
        }

        let path_s = short_path(self.part_path).into_owned();
        let img_s = short_path(&target_path).into_owned();
        if self.zip_index.resolve(&target_path).is_none() {
            let warning = StructuredWarning::import_missing_image(path_s, img_s, false);
            return Ok(self.fail_media(target_path, warning, emit_warnings));
        }

        let mut raw = Vec::new();
        read_zip_into(
            self.archive,
            self.zip_index,
            &target_path,
            &mut raw,
            self.zip_budget,
        )?;
        let hint = self
            .content_types
            .mime_for(&target_path)
            .unwrap_or_else(|| guess_mime(&target_path));
        let clean_mime = sanitize_mime_type(hint, &raw);
        let guessed_mime = guess_mime(&target_path);
        let is_supported_mime = matches!(
            clean_mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"
        );
        let has_supported_hint = is_supported_mime
            || matches!(
                guessed_mime,
                "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/svg+xml"
            );

        if raw.len() > MAX_IMAGE_ASSET_BYTES {
            if has_supported_hint {
                let warning = StructuredWarning::general(format!(
                    "{path_s}: unreadable image '{img_s}' exceeds maximum size of {MAX_IMAGE_ASSET_BYTES} bytes and was omitted"
                ));
                return Ok(self.fail_media(target_path, warning, emit_warnings));
            }
            let fmt = unsupported_format_label(&target_path, Some(hint));
            if emit_warnings {
                self.unsupported_media().record(fmt.clone());
            }
            self.media_cache
                .insert(target_path, CachedMedia::Unsupported(fmt));
            return Ok(None);
        }

        if is_supported_mime {
            match probe_image_intrinsic_dims(&clean_mime, &raw) {
                dims @ (Ok(_) | Err(ImageRejection::PixelLimit(_))) => {
                    let aid = if clean_mime.eq_ignore_ascii_case("image/svg+xml") {
                        self.assets.insert_with_dims(
                            target_path.clone(),
                            clean_mime,
                            raw,
                            dims.map_err(|e| e.to_string()),
                        )
                    } else {
                        // Raster pixel decode is deferred to compile/inspection (matching EPUB
                        // import speed) after header-only format and dimension validation passes.
                        self.assets.insert(target_path.clone(), clean_mime, raw)
                    };
                    self.media_cache
                        .insert(target_path, CachedMedia::Loaded(aid.clone()));
                    if is_floating {
                        self.stats.floating_images_inlined =
                            self.stats.floating_images_inlined.saturating_add(1);
                    }
                    return Ok(Some(Block::Image {
                        asset_id: aid,
                        alt,
                        caption: None,
                    }));
                }
                Err(reason) => {
                    let warning = StructuredWarning::general(format!(
                        "{path_s}: corrupt or unreadable image '{img_s}' ({reason}) was omitted"
                    ));
                    return Ok(self.fail_media(target_path, warning, emit_warnings));
                }
            }
        }

        if has_supported_hint {
            let warning = StructuredWarning::general(format!(
                "{path_s}: corrupt or unreadable image '{img_s}' was omitted"
            ));
            return Ok(self.fail_media(target_path, warning, emit_warnings));
        }

        let fmt = unsupported_format_label(&target_path, Some(hint));
        if emit_warnings {
            self.unsupported_media().record(fmt.clone());
        }
        self.media_cache
            .insert(target_path, CachedMedia::Unsupported(fmt));
        Ok(None)
    }
}

fn unsupported_format_label(path: &str, mime: Option<&str>) -> String {
    if let Some((_, ext)) = path.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 8
    {
        return ext.to_ascii_uppercase();
    }
    if let Some(m) = mime {
        let lower = m.to_ascii_lowercase();
        if lower.contains("emf") {
            return "EMF".to_string();
        }
        if lower.contains("wmf") {
            return "WMF".to_string();
        }
        if lower.contains("tiff") {
            return "TIFF".to_string();
        }
        if lower.contains("bmp") {
            return "BMP".to_string();
        }
    }
    "MEDIA".to_string()
}

pub(super) fn parse_drawing<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
) -> Result<(), ImportError> {
    let target_depth = *depth;
    let mut tags = DrawingTags::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                tags.inspect(&e)?;
                if local_name(e.name().into_inner()) == b"txbxContent" {
                    // Drop text box contents cleanly instead of flattening floating callouts into body prose.
                    skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                tags.inspect(&e)?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(
                    ctx.part_path,
                    &err,
                )));
            }
            _ => {}
        }
    }

    let DrawingTags {
        is_floating,
        alt_text,
        has_textbox,
        has_shape_or_chart,
        has_picture,
        blip_rel,
        svg_blip_rel,
    } = tags;
    if has_textbox {
        ctx.stats.text_boxes_dropped = ctx.stats.text_boxes_dropped.saturating_add(1);
        return Ok(());
    }
    if has_picture && blip_rel.is_none() && svg_blip_rel.is_none() {
        ctx.warn_picture_without_rel(&alt_text, "a:blip");
    }
    // Prefer vector `<asvg:svgBlip>` over raster `<a:blip>` fallback when both are present,
    // automatically falling back to `<a:blip>` if the SVG is linked, missing, or invalid.
    let mut imported_image = false;
    let has_raster_fallback = blip_rel.is_some();
    if let Some((svg_rel_id, svg_is_link)) = svg_blip_rel {
        if svg_is_link {
            if !has_raster_fallback {
                let url = ctx
                    .rels
                    .by_id
                    .get(&svg_rel_id)
                    .map(|r| match &r.target {
                        RelTarget::External(u) => u.clone(),
                        RelTarget::Internal(p) => p.clone(),
                    })
                    .unwrap_or_else(|| svg_rel_id.clone());
                let path_s = short_path(ctx.part_path).into_owned();
                let url_s = short_path(&url).into_owned();
                ctx.picture_warnings().push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::ImportRemoteImageOmitted {
                        path: path_s,
                        url: url_s,
                    })
                });
            }
        } else if let Some(img) = ctx.resolve_image_rel_with_warnings(
            &svg_rel_id,
            alt_text.clone(),
            is_floating,
            !has_raster_fallback,
        )? {
            out_images.push(img);
            imported_image = true;
        }
    }
    if !imported_image {
        if let Some((rel_id, is_link)) = blip_rel {
            if is_link {
                let url = ctx
                    .rels
                    .by_id
                    .get(&rel_id)
                    .map(|r| match &r.target {
                        RelTarget::External(u) => u.clone(),
                        RelTarget::Internal(p) => p.clone(),
                    })
                    .unwrap_or_else(|| rel_id.clone());
                let path_s = short_path(ctx.part_path).into_owned();
                let url_s = short_path(&url).into_owned();
                ctx.picture_warnings().push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::ImportRemoteImageOmitted {
                        path: path_s,
                        url: url_s,
                    })
                });
            } else if let Some(img) = ctx.resolve_image_rel(&rel_id, alt_text, is_floating)? {
                out_images.push(img);
            }
        } else if has_shape_or_chart && !has_picture {
            ctx.stats.shapes_omitted = ctx.stats.shapes_omitted.saturating_add(1);
        }
    }
    Ok(())
}

/// What the tags inside one `w:drawing` say.
#[derive(Default)]
struct DrawingTags {
    is_floating: bool,
    alt_text: String,
    has_textbox: bool,
    has_shape_or_chart: bool,
    /// Whether there is a picture, also one that names no relationship.
    has_picture: bool,
    /// The relationship ID of the first `a:blip` that has one, and whether it links to a file
    /// outside the document.
    blip_rel: Option<(String, bool)>,
    /// The same for `asvg:svgBlip`.
    svg_blip_rel: Option<(String, bool)>,
}

impl DrawingTags {
    fn inspect(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let loc = local_name(e.name().into_inner());
        match loc {
            b"anchor" => self.is_floating = true,
            b"docPr" if self.alt_text.is_empty() => {
                if let Some(descr) = attr_value(e, b"descr")?.filter(|s| !s.trim().is_empty()) {
                    self.alt_text = descr.trim().to_string();
                } else if let Some(title) =
                    attr_value(e, b"title")?.filter(|s| !s.trim().is_empty())
                {
                    self.alt_text = title.trim().to_string();
                }
            }
            b"txbxContent" => self.has_textbox = true,
            b"wsp" | b"chart" | b"relIds" | b"graphicData" => {
                // `graphicData` only marks shape if URI names diagram/chart/wordprocessingShape.
                if loc == b"graphicData" {
                    if let Some(uri) = attr_value(e, b"uri")?
                        && (uri.contains("diagram")
                            || uri.contains("chart")
                            || uri.contains("wordprocessingShape")
                            || uri.contains("wordprocessingGroup"))
                    {
                        self.has_shape_or_chart = true;
                    }
                } else {
                    self.has_shape_or_chart = true;
                }
            }
            b"blip" | b"svgBlip" => {
                self.has_picture = true;
                let found = if loc == b"blip" {
                    &mut self.blip_rel
                } else {
                    &mut self.svg_blip_rel
                };
                if found.is_none() {
                    *found = match rel_id(e, &[b"embed"])? {
                        Some(embed) => Some((embed, false)),
                        None => rel_id(e, &[b"link"])?.map(|link| (link, true)),
                    };
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn parse_pict<R: Read + std::io::Seek>(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    ctx: &mut DocxParseContext<'_, R>,
    out_images: &mut Vec<Block>,
    has_vml_hr: &mut bool,
) -> Result<(), ImportError> {
    let target_depth = *depth;
    let mut has_textbox = false;
    let mut picture: Option<VmlPicture> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut picture)?;
                if matches!(
                    local_name(e.name().into_inner()),
                    b"textbox" | b"txbxContent"
                ) {
                    skip_subtree(reader, depth, ctx.part_path, ctx.content_budget)?;
                }
            }
            Ok(Event::Empty(e)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}",
                            ctx.part_path
                        ),
                    ));
                }
                ctx.content_budget.add_xml_element()?;
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut picture)?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(
                    ctx.part_path,
                    &err,
                )));
            }
            _ => {}
        }
    }

    if has_textbox {
        ctx.stats.text_boxes_dropped = ctx.stats.text_boxes_dropped.saturating_add(1);
    } else if let Some(VmlPicture { rel_id, alt }) = picture {
        match rel_id {
            Some(rel_id) => out_images.extend(ctx.resolve_image_rel(&rel_id, alt, false)?),
            None => ctx.warn_picture_without_rel(&alt, "v:imagedata"),
        }
    }
    Ok(())
}

/// The picture of a `w:pict`, also one that names no relationship.
struct VmlPicture {
    rel_id: Option<String>,
    alt: String,
}

fn inspect_pict_tag(
    e: &BytesStart<'_>,
    has_textbox: &mut bool,
    has_vml_hr: &mut bool,
    picture: &mut Option<VmlPicture>,
) -> Result<(), ImportError> {
    match local_name(e.name().into_inner()) {
        b"rect" => {
            if let Some(hr) = attr_value(e, b"hr")?
                && matches!(hr.to_ascii_lowercase().as_str(), "t" | "true" | "1")
            {
                *has_vml_hr = true;
            }
        }
        b"textbox" | b"txbxContent" => *has_textbox = true,
        b"imagedata" if picture.as_ref().is_none_or(|p| p.rel_id.is_none()) => {
            *picture = Some(VmlPicture {
                rel_id: rel_id(e, &[b"r:id", b"relid", b"id"])?,
                alt: attr_value(e, b"title")?.unwrap_or_default(),
            });
        }
        _ => {}
    }
    Ok(())
}
