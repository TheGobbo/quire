//! Print settings belong to the new file. Reusing a source catalog's
//! copy count, page range or scaling can change what comes out of the printer.
use crate::model::{
    CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec, PageDirection, QUIRE_VERSION,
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
/// job applied and the paper caliper it read.
pub(crate) enum PrintFile {
    Sheets { creep_mm: f64, caliper_mm: f64 },
    Calibration,
}

/// Records the settings behind a print file in `/Info /Keywords`, so a file found
/// later says how it was made. Every other document information entry, such as
/// the source's title and author, stays as it was.
pub(crate) fn record_settings(doc: &mut Document, spec: &ImpositionSpec, file: &PrintFile) {
    let keywords = Object::string_literal(settings_keywords(spec, file));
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

/// Plain ASCII naming no path, person or time, so the same settings always give
/// the same bytes.
fn settings_keywords(spec: &ImpositionSpec, file: &PrintFile) -> String {
    // Adding zero prints a negative zero as +0.00.
    let pair = |x: f64, y: f64| format!("{:+.2}/{:+.2} mm", x + 0.0, y + 0.0);
    let flip = match spec.flip_edge {
        FlipEdge::ShortEdge => "short-edge flip",
        FlipEdge::LongEdge => "long-edge flip",
    };
    let sheet = format!("{}x{} mm", spec.sheet_width_mm, spec.sheet_height_mm);
    let offsets = format!(
        "middle {}; back {}",
        pair(spec.print_offset_x_mm, spec.print_offset_y_mm),
        pair(spec.back_offset_x_mm, spec.back_offset_y_mm)
    );
    match file {
        PrintFile::Calibration => {
            format!("Quire {QUIRE_VERSION}; Calibration sheet; {sheet}; {flip}; {offsets}")
        }
        PrintFile::Sheets {
            creep_mm,
            caliper_mm,
        } => {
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
            format!(
                "Quire {QUIRE_VERSION}; {format}; {sheet}; {duplex}; {flip}; {offsets}; \
                 creep {creep} {:.2} mm; caliper {:.3} mm",
                creep_mm + 0.0,
                caliper_mm
            )
        }
    }
}
