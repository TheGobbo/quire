use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::diagnostics::StructuredWarning;
use quire_core::images::{
    ImageRejection, MAX_IMAGE_ASSET_BYTES, probe_image_intrinsic_dims, sanitize_mime_type,
};
use quire_core::importer::budget::{format_bounded_display, short_path};
use quire_core::importer::zip_io::{guess_mime, read_zip_into};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{AssetId, Block};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::DocxParseContext;
use crate::opc::{RelTarget, attr_value, attr_value_qualified, local_name, skip_subtree};

pub(super) enum CachedMedia {
    Loaded(AssetId),
    Unsupported(String),
    Corrupt,
    Missing,
}

impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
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
                self.warnings.push_structured_with(|| {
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
                    self.warnings.push_structured_with(|| {
                        StructuredWarning::import_remote_image_omitted(path_s, url_s)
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
                            self.warnings.push_structured_with(|| {
                                StructuredWarning::import_remote_image_omitted(path_s, raw_s)
                            });
                        } else {
                            self.warnings.push_structured_with(|| {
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
                        self.stats.unsupported_media_formats.insert(fmt.clone());
                        self.stats.unsupported_media_count =
                            self.stats.unsupported_media_count.saturating_add(1);
                    }
                    Ok(None)
                }
                CachedMedia::Corrupt => Ok(None),
                CachedMedia::Missing => Ok(None),
            };
        }

        if self.zip_index.resolve(&target_path).is_none() {
            self.media_cache
                .insert(target_path.clone(), CachedMedia::Missing);
            if emit_warnings {
                let path_s = short_path(self.part_path).into_owned();
                let img_s = short_path(&target_path).into_owned();
                self.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(path_s, img_s, false)
                });
            }
            return Ok(None);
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
                if emit_warnings {
                    let path_s = short_path(self.part_path).into_owned();
                    let img_s = short_path(&target_path).into_owned();
                    self.warnings.push_structured_with(|| {
                        StructuredWarning::general(format!(
                            "{path_s}: unreadable image '{img_s}' exceeds maximum size of {MAX_IMAGE_ASSET_BYTES} bytes and was omitted"
                        ))
                    });
                    self.stats.corrupt_media_count =
                        self.stats.corrupt_media_count.saturating_add(1);
                }
                self.media_cache.insert(target_path, CachedMedia::Corrupt);
            } else {
                let fmt = unsupported_format_label(&target_path, Some(hint));
                if emit_warnings {
                    self.stats.unsupported_media_formats.insert(fmt.clone());
                    self.stats.unsupported_media_count =
                        self.stats.unsupported_media_count.saturating_add(1);
                }
                self.media_cache
                    .insert(target_path, CachedMedia::Unsupported(fmt));
            }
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
                    if emit_warnings {
                        let path_s = short_path(self.part_path).into_owned();
                        let img_s = short_path(&target_path).into_owned();
                        self.warnings.push_structured_with(|| {
                            StructuredWarning::general(format!(
                                "{path_s}: corrupt or unreadable image '{img_s}' ({reason}) was omitted"
                            ))
                        });
                        self.stats.corrupt_media_count =
                            self.stats.corrupt_media_count.saturating_add(1);
                    }
                    self.media_cache.insert(target_path, CachedMedia::Corrupt);
                    return Ok(None);
                }
            }
        }

        if has_supported_hint {
            if emit_warnings {
                let path_s = short_path(self.part_path).into_owned();
                let img_s = short_path(&target_path).into_owned();
                self.warnings.push_structured_with(|| {
                    StructuredWarning::general(format!(
                        "{path_s}: corrupt or unreadable image '{img_s}' was omitted"
                    ))
                });
                self.stats.corrupt_media_count = self.stats.corrupt_media_count.saturating_add(1);
            }
            self.media_cache.insert(target_path, CachedMedia::Corrupt);
            return Ok(None);
        }

        let fmt = unsupported_format_label(&target_path, Some(hint));
        if emit_warnings {
            self.stats.unsupported_media_formats.insert(fmt.clone());
            self.stats.unsupported_media_count =
                self.stats.unsupported_media_count.saturating_add(1);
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
    let mut is_floating = false;
    let mut alt_text = String::new();
    let mut has_textbox = false;
    let mut has_shape_or_chart = false;
    let mut found_blip_rel: Option<(String, bool)> = None; // (rId, is_link)
    let mut found_svg_blip_rel: Option<(String, bool)> = None; // (rId, is_link)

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
                inspect_drawing_tag(
                    &e,
                    &mut is_floating,
                    &mut alt_text,
                    &mut has_textbox,
                    &mut has_shape_or_chart,
                    &mut found_blip_rel,
                    &mut found_svg_blip_rel,
                )?;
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
                inspect_drawing_tag(
                    &e,
                    &mut is_floating,
                    &mut alt_text,
                    &mut has_textbox,
                    &mut has_shape_or_chart,
                    &mut found_blip_rel,
                    &mut found_svg_blip_rel,
                )?;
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
        return Ok(());
    }
    // Prefer vector `<asvg:svgBlip>` over raster `<a:blip>` fallback when both are present,
    // automatically falling back to `<a:blip>` if the SVG is linked, missing, or invalid.
    let mut imported_image = false;
    let has_raster_fallback = found_blip_rel.is_some();
    if let Some((svg_rel_id, svg_is_link)) = found_svg_blip_rel {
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
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_remote_image_omitted(path_s, url_s)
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
        if let Some((rel_id, is_link)) = found_blip_rel {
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
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_remote_image_omitted(path_s, url_s)
                });
            } else if let Some(img) = ctx.resolve_image_rel(&rel_id, alt_text, is_floating)? {
                out_images.push(img);
            }
        } else if has_shape_or_chart {
            ctx.stats.shapes_omitted = ctx.stats.shapes_omitted.saturating_add(1);
        }
    }
    Ok(())
}

fn inspect_drawing_tag(
    e: &BytesStart<'_>,
    is_floating: &mut bool,
    alt_text: &mut String,
    has_textbox: &mut bool,
    has_shape_or_chart: &mut bool,
    found_blip_rel: &mut Option<(String, bool)>,
    found_svg_blip_rel: &mut Option<(String, bool)>,
) -> Result<(), ImportError> {
    let loc = local_name(e.name().into_inner());
    match loc {
        b"anchor" => *is_floating = true,
        b"docPr" if alt_text.is_empty() => {
            if let Some(descr) = attr_value(e, b"descr")?.filter(|s| !s.trim().is_empty()) {
                *alt_text = descr.trim().to_string();
            } else if let Some(title) = attr_value(e, b"title")?.filter(|s| !s.trim().is_empty()) {
                *alt_text = title.trim().to_string();
            }
        }
        b"txbxContent" => *has_textbox = true,
        b"wsp" | b"chart" | b"relIds" | b"graphicData" => {
            // `graphicData` only marks shape if URI names diagram/chart/wordprocessingShape.
            if loc == b"graphicData" {
                if let Some(uri) = attr_value(e, b"uri")?
                    && (uri.contains("diagram")
                        || uri.contains("chart")
                        || uri.contains("wordprocessingShape")
                        || uri.contains("wordprocessingGroup"))
                {
                    *has_shape_or_chart = true;
                }
            } else {
                *has_shape_or_chart = true;
            }
        }
        b"blip" if found_blip_rel.is_none() => {
            if let Some(embed) = attr_value(e, b"embed")?.filter(|s| !s.is_empty()) {
                *found_blip_rel = Some((embed, false));
            } else if let Some(link) = attr_value(e, b"link")?.filter(|s| !s.is_empty()) {
                *found_blip_rel = Some((link, true));
            }
        }
        b"svgBlip" if found_svg_blip_rel.is_none() => {
            if let Some(embed) = attr_value(e, b"embed")?.filter(|s| !s.is_empty()) {
                *found_svg_blip_rel = Some((embed, false));
            } else if let Some(link) = attr_value(e, b"link")?.filter(|s| !s.is_empty()) {
                *found_svg_blip_rel = Some((link, true));
            }
        }
        _ => {}
    }
    Ok(())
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
    let mut img_rel: Option<(String, String)> = None; // (rId, alt)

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
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut img_rel)?;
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
                inspect_pict_tag(&e, &mut has_textbox, has_vml_hr, &mut img_rel)?;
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
    } else if let Some((rel_id, alt)) = img_rel
        && let Some(img) = ctx.resolve_image_rel(&rel_id, alt, false)?
    {
        out_images.push(img);
    }
    Ok(())
}

fn inspect_pict_tag(
    e: &BytesStart<'_>,
    has_textbox: &mut bool,
    has_vml_hr: &mut bool,
    img_rel: &mut Option<(String, String)>,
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
        b"imagedata" if img_rel.is_none() => {
            let rid = attr_value_qualified(e, Some(b"r"), b"id")?
                .or(attr_value(e, b"relid")?)
                .or(attr_value(e, b"id")?);
            if let Some(id) = rid.filter(|s| !s.is_empty()) {
                let alt = attr_value(e, b"title")?.unwrap_or_default();
                *img_rel = Some((id, alt));
            }
        }
        _ => {}
    }
    Ok(())
}
