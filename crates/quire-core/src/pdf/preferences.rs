//! Print settings belong to the new file. Reusing a source catalog's
//! copy count, page range or scaling can change what comes out of the printer.
use crate::model::{
    CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec, PageDirection,
    QUIRE_VERSION, ScalingMode,
};
use lopdf::{Dictionary, Document, Object};

pub(super) fn page_direction(doc: &Document) -> Option<PageDirection> {
    let prefs = doc.catalog().ok()?.get(b"ViewerPreferences").ok()?;
    let direction = doc
        .dereference(prefs)
        .ok()?
        .1
        .as_dict()
        .ok()?
        .get(b"Direction")
        .ok()?;
    match doc.dereference(direction).ok()?.1.as_name().ok()? {
        b"R2L" => Some(PageDirection::Rtl),
        b"L2R" => Some(PageDirection::Ltr),
        _ => None,
    }
}

/// Only files that pair the two faces in one print pass request automatic duplex.
pub(crate) fn for_print(duplex: Option<FlipEdge>, direction: Option<PageDirection>) -> Dictionary {
    let mut prefs = Dictionary::new();
    prefs.set("PrintScaling", Object::Name(b"None".to_vec()));
    prefs.set(
        "Duplex",
        match duplex {
            Some(FlipEdge::ShortEdge) => "DuplexFlipShortEdge",
            Some(FlipEdge::LongEdge) => "DuplexFlipLongEdge",
            None => "Simplex",
        },
    );
    if let Some(direction) = direction {
        prefs.set(
            "Direction",
            match direction {
                PageDirection::Ltr => "L2R",
                PageDirection::Rtl => "R2L",
            },
        );
    }
    prefs
}

/// What a print file was made for. Imposed sheets also depend on the creep the
/// job applied and the paper caliper it read. A test print's spec is rewritten
/// for one sample sheet, so its file says it is one.
pub(crate) enum PrintFile {
    Sheets {
        test_print: bool,
        creep_mm: f64,
        caliper_mm: f64,
    },
    Calibration,
}

/// Builds the `/Info /Keywords` PDF string object recording print settings.
pub(crate) fn settings_keywords_object(spec: &ImpositionSpec, file: &PrintFile) -> Object {
    Object::string_literal(settings_keywords(spec, file))
}

/// Records the settings behind a print file in `/Info /Keywords`, so a file found
/// later says how it was made. A source's own keywords are replaced; every other
/// document information entry, such as its title and author, stays as it was.
pub(crate) fn record_settings(doc: &mut Document, spec: &ImpositionSpec, file: &PrintFile) {
    let keywords = settings_keywords_object(spec, file);
    let info_id = doc.trailer.get(b"Info").and_then(Object::as_reference).ok();
    if let Some(id) = info_id
        && let Ok(info) = doc.get_dictionary_mut(id)
    {
        info.set("Keywords", keywords);
    } else if let Ok(Object::Dictionary(info)) = doc.trailer.get_mut(b"Info") {
        info.set("Keywords", keywords);
    } else {
        let mut info = Dictionary::new();
        info.set("Keywords", keywords);
        let id = doc.add_object(info);
        doc.trailer.set("Info", Object::Reference(id));
    }
}

/// Millimetres to the hundredth, so a size worked out in inches, such as
/// 8.5 x 25.4, prints as the 215.9 it means.
fn hundredths(mm: f64) -> f64 {
    (mm * 100.0).round() / 100.0
}

/// A signed length to the hundredth. Rounding first and then adding zero
/// prints any value that rounds to zero, a negative zero included, as +0.00.
pub(crate) fn signed_mm(mm: f64) -> String {
    format!("{:+.2}", hundredths(mm) + 0.0)
}

/// Plain ASCII naming no path, person or time, so the same settings always give
/// the same bytes.
fn settings_keywords(spec: &ImpositionSpec, file: &PrintFile) -> String {
    let pair = |x: f64, y: f64| format!("{}/{} mm", signed_mm(x), signed_mm(y));
    let flip = match spec.flip_edge {
        FlipEdge::ShortEdge => "short-edge flip",
        FlipEdge::LongEdge => "long-edge flip",
    };
    let sheet = format!(
        "{}x{} mm",
        hundredths(spec.sheet_width_mm),
        hundredths(spec.sheet_height_mm)
    );
    let offsets = format!(
        "shift {}; back {}",
        pair(spec.print_offset_x_mm, spec.print_offset_y_mm),
        pair(spec.back_offset_x_mm, spec.back_offset_y_mm)
    );
    match file {
        PrintFile::Calibration => {
            format!("Quire {QUIRE_VERSION}; Calibration sheet; {sheet}; {flip}; {offsets}")
        }
        PrintFile::Sheets {
            test_print,
            creep_mm,
            caliper_mm,
        } => {
            let kind = if *test_print { "Test print; " } else { "" };
            let format = match spec.format {
                ImpositionFormat::Folio => "Folio",
                ImpositionFormat::Quarto => "Quarto",
                ImpositionFormat::Octavo => "Octavo",
                ImpositionFormat::Sextodecimo => "Sextodecimo",
            };
            let duplex = match spec.duplex_mode {
                DuplexMode::Duplex => "duplex",
                DuplexMode::ManualDuplex => "manual duplex",
                DuplexMode::FrontsOnly => "fronts only",
                DuplexMode::BacksOnly => "backs only",
            };
            let creep = match spec.creep_mode {
                CreepMode::Auto => "auto",
                CreepMode::Manual => "manual",
            };
            let scaling = match spec.scaling_mode {
                ScalingMode::Original => "original",
                ScalingMode::Fit => "fit",
            };
            format!(
                "Quire {QUIRE_VERSION}; {kind}{format}; {sheet}; {duplex}; {flip}; {offsets}; \
                 creep {creep} {:.2} mm; caliper {:.3} mm; margin {:.2} mm; scaling {scaling}",
                hundredths(*creep_mm) + 0.0,
                caliper_mm,
                hundredths(spec.sheet_margin_mm) + 0.0
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Letter sheet worked out in inches and a correction that rounds to zero
    /// print as the values they mean.
    #[test]
    fn keywords_print_rounded_sizes_and_never_a_negative_zero() {
        let spec = ImpositionSpec {
            sheet_width_mm: 8.5 * 25.4,
            sheet_height_mm: 11.0 * 25.4,
            print_offset_x_mm: -0.004,
            print_offset_y_mm: -0.0,
            back_offset_x_mm: 0.004,
            back_offset_y_mm: -1.256,
            ..Default::default()
        };
        assert_eq!(signed_mm(-0.004), "+0.00");
        let keywords = settings_keywords(&spec, &PrintFile::Calibration);
        assert!(
            keywords.ends_with(
                "; 215.9x279.4 mm; long-edge flip; shift +0.00/+0.00 mm; back +0.00/-1.26 mm"
            ),
            "{keywords}"
        );
    }
}
