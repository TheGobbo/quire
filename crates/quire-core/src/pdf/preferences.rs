//! Print settings belong to the new file. Reusing a source catalog's
//! copy count, page range or scaling can change what comes out of the printer.
use crate::model::{FlipEdge, PageDirection};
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
