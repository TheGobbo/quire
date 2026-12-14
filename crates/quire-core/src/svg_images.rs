//! SVG data URLs bypass Typst's linked-file resolver. Check their actual raster headers
//! before passing the original document to either Typst or a browser image element.

use std::io::Read;

use data_url::DataUrl;
use flate2::read::GzDecoder;
use roxmltree::{Document, ParsingOptions};

use crate::images::{ImageRejection, MAX_IMAGE_ASSET_BYTES, probe_image_intrinsic_dims};
use crate::policy::{MAX_ARCHIVE_TOTAL_BYTES, MAX_EMBEDDED_SVG_DEPTH};

pub(crate) fn check_svg_images(bytes: &[u8]) -> Result<(), ImageRejection> {
    let mut remaining = MAX_ARCHIVE_TOTAL_BYTES;
    check_document(bytes, 0, &mut remaining)
}

fn check_document(bytes: &[u8], depth: usize, remaining: &mut usize) -> Result<(), ImageRejection> {
    if depth > MAX_EMBEDDED_SVG_DEPTH {
        return Err(ImageRejection::Invalid(
            "SVG image nesting is too deep".into(),
        ));
    }
    let xml = std::str::from_utf8(bytes)
        .map_err(|_| ImageRejection::Invalid("SVG asset is not valid UTF-8 text".into()))?;
    if !xml.contains("href") && !xml.contains("src") {
        return Ok(());
    }
    // Match usvg's XML and data-URL decoding, including local entities and percent escapes.
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|e| format!("invalid SVG image: {e}"))?;
    for node in doc
        .descendants()
        .filter(|node| matches!(node.tag_name().name(), "image" | "feImage" | "use" | "img"))
    {
        for attr in node
            .attributes()
            .filter(|attr| matches!(attr.name(), "href" | "src"))
        {
            check_reference(attr.value(), depth, remaining)?;
        }
    }
    Ok(())
}

fn check_reference(href: &str, depth: usize, remaining: &mut usize) -> Result<(), ImageRejection> {
    let Ok(url) = DataUrl::process(href) else {
        return Ok(());
    };
    let Ok((mut data, _)) = url.decode_to_vec() else {
        return Ok(());
    };
    *remaining = remaining
        .checked_sub(data.len())
        .ok_or(ImageRejection::TooLarge)?;
    if image::guess_format(&data).is_ok() {
        probe_image_intrinsic_dims("", &data)?.check_pixels()?;
    } else if url.mime_type().matches("image", "svg+xml")
        || url.mime_type().matches("text", "plain")
    {
        // usvg accepts SVGZ inside a data URL and otherwise inflates it without a cap.
        if data.starts_with(&[0x1f, 0x8b]) {
            let limit = MAX_IMAGE_ASSET_BYTES.min(*remaining);
            let mut xml = Vec::new();
            GzDecoder::new(&data[..])
                .take(limit as u64 + 1)
                .read_to_end(&mut xml)
                .map_err(|e| format!("invalid compressed SVG image: {e}"))?;
            if xml.len() > limit {
                return Err(ImageRejection::TooLarge);
            }
            *remaining -= xml.len();
            data = xml;
        }
        check_document(&data, depth + 1, remaining)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use base64::{Engine, engine::general_purpose::STANDARD};
    use flate2::{Compression, write::GzEncoder};

    use super::*;
    use crate::images::{
        ImageIntrinsicDims, MAX_IMAGE_PIXELS, RasterOverflow, check_image_preview, inspect_image,
        manuscript_image, validate_and_decode_image_asset,
    };
    use crate::model::{Asset, AssetId, ImageSpec, LayoutSpec};

    const SVG: &str = "image/svg+xml";
    // One-pixel GIF frames on 1 x 1 and 9000 x 9000 canvases.
    const SMALL: &str = "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
    const LARGE: &str = "R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==";

    fn svg(content: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{content}</svg>"#
        )
    }

    fn nested(bytes: &[u8]) -> String {
        svg(&format!(
            r#"<image href="data:image/svg+xml;base64,{}"/>"#,
            STANDARD.encode(bytes)
        ))
    }

    #[test]
    fn embedded_raster_checks_follow_svg_references_before_preview_or_print() {
        let inner = svg(&format!(r#"<image href="data:image/gif;base64,{LARGE}"/>"#));
        let mut compressed = GzEncoder::new(Vec::new(), Compression::fast());
        compressed.write_all(inner.as_bytes()).unwrap();
        let limit = RasterOverflow {
            width_px: 9000,
            height_px: 9000,
            max_pixels: MAX_IMAGE_PIXELS as u32,
        };
        for document in [
            nested(inner.as_bytes()),
            nested(&compressed.finish().unwrap()),
            svg(&format!(
                r#"<feImage xlink:href="d&#97;ta:image/png;base64,{}"/>"#,
                LARGE.replace('/', "%2F")
            )),
            format!("<!--{}-->{inner}", " ".repeat(1100)),
            inner,
        ] {
            let bytes = document.as_bytes();
            let blocked = ImageRejection::PixelLimit(limit);
            assert_eq!(check_image_preview(SVG, bytes), Err(blocked.clone()));
            assert_eq!(validate_and_decode_image_asset(SVG, bytes), Err(blocked));
            let (mime, dims) = manuscript_image(SVG, bytes).unwrap();
            assert_eq!(mime, SVG);
            for asset in [
                Asset::new(mime, bytes.to_vec()),
                Asset::with_intrinsic_dims(mime, bytes.to_vec(), Ok(dims)),
                Asset::with_intrinsic_dims(
                    mime,
                    bytes.to_vec(),
                    Ok(ImageIntrinsicDims::Svg {
                        width: 10.0,
                        height: 10.0,
                    }),
                ),
            ] {
                assert!(asset.cached_intrinsic_dims().is_err());
                let diagnostic = inspect_image(
                    &AssetId("plate".into()),
                    &asset,
                    &ImageSpec::default(),
                    &LayoutSpec::default(),
                );
                assert_eq!(diagnostic.raster_overflow, Some(limit));
                assert_eq!(asset.bytes, bytes);
            }
        }
    }

    #[test]
    fn safe_embeds_and_large_vector_viewports_keep_their_svg_dimensions() {
        let small = svg(&format!(
            r#"<image xlink:href="data:image/gif;base64,{SMALL}"/>"#
        ));
        for document in [
            nested(small.as_bytes()),
            small,
            svg(&format!(
                r#"<!-- <image href="data:image/gif;base64,{LARGE}"/> -->"#
            )),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="9000" height="9000"/>"#.into(),
        ] {
            let bytes = document.as_bytes();
            check_image_preview(SVG, bytes).unwrap();
            assert!(matches!(
                validate_and_decode_image_asset(SVG, bytes),
                Ok((SVG, ImageIntrinsicDims::Svg { .. }))
            ));
        }
    }

    #[test]
    fn nested_documents_respect_the_depth_and_inflated_byte_budgets() {
        let mut doc = svg("");
        for _ in 0..MAX_EMBEDDED_SVG_DEPTH {
            doc = nested(doc.as_bytes());
        }
        assert!(check_svg_images(doc.as_bytes()).is_ok());
        assert!(check_svg_images(nested(doc.as_bytes()).as_bytes()).is_err());

        let mut compressed = GzEncoder::new(Vec::new(), Compression::fast());
        compressed.write_all(doc.as_bytes()).unwrap();
        let bytes = compressed.finish().unwrap();
        let mut remaining = bytes.len() + doc.len() - 1;
        assert_eq!(
            check_document(nested(&bytes).as_bytes(), 0, &mut remaining),
            Err(ImageRejection::TooLarge)
        );
    }
}
