mod budgets;
mod css_align;
mod css_font;
mod footnotes_encoding;
mod linked_notes;
mod structure;
mod tables_figures;
mod tag_soup;
mod toc_shapes;

use std::io::Cursor;

use quire_core::model::{Block, Inline, LiteraryNode, TextAlign};

use super::*;

pub(super) const MINIMAL_PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE,
];

pub(super) fn build_epub(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        for (path, data) in entries {
            zw.start_file(*path, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf.into_inner()
}

pub(super) fn build_single_chapter_epub(body_html: &str, with_drm_xml: bool) -> Vec<u8> {
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    let mut zw = zip::ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zw.start_file("META-INF/container.xml", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();

    if with_drm_xml {
        zw.start_file("META-INF/encryption.xml", opts).unwrap();
        zw.write_all(
                br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            )
            .unwrap();
    }

    zw.start_file("OEBPS/content.opf", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Budget Test</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();

    zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch 1</title></head><body>"#,
        )
        .unwrap();
    zw.write_all(body_html.as_bytes()).unwrap();
    zw.write_all(b"</body></html>").unwrap();
    zw.finish().unwrap();
    buf.into_inner()
}

pub(super) fn import_chapter_blocks(body_html: &str) -> Vec<Block> {
    let epub = build_single_chapter_epub(body_html, false);
    let work = EpubImporter.import(&epub).expect("single chapter import");
    work.tree.into_iter().flat_map(|n| n.blocks).collect()
}

/// Imports a one-document book whose NCX points each `(label, fragment id)` pair at
/// `book.xhtml#id`, so the document is split on those anchors.
pub(super) fn import_fragment_book(toc: &[(&str, &str)], body_html: &str) -> Work {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Fragments</dc:title><dc:language>en</dc:language></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="book.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="c1"/></spine></package>"#;
    let nav_points: String = toc
        .iter()
        .map(|(label, id)| {
            format!(
                r#"<navPoint><navLabel><text>{label}</text></navLabel><content src="book.xhtml#{id}"/></navPoint>"#
            )
        })
        .collect();
    let ncx = format!("<ncx><navMap>{nav_points}</navMap></ncx>");
    let book = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Book</title></head><body>{body_html}</body></html>"#
    );
    EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/toc.ncx", ncx.as_bytes()),
            ("OEBPS/book.xhtml", book.as_bytes()),
        ]))
        .expect("fragment book import")
}

/// Imports a one-chapter book whose chapter is exactly `xhtml`, markup errors included.
pub(super) fn import_document_blocks(xhtml: &str) -> Vec<Block> {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Document</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    let work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/ch1.xhtml", xhtml.as_bytes()),
        ]))
        .expect("document import");
    work.tree.into_iter().flat_map(|n| n.blocks).collect()
}

/// Imports one chapter beside a manifest stylesheet and returns the work.
pub(super) fn import_styled_chapter(css: &str, chapter_xhtml: &str) -> Work {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Styled</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="styles.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/styles.css", css.as_bytes()),
            ("OEBPS/ch1.xhtml", chapter_xhtml.as_bytes()),
        ]))
        .expect("styled chapter import")
}

/// The import's warnings besides the structure summary that every import emits.
pub(super) fn warnings_besides_summary(work: &Work) -> Vec<&str> {
    work.structured_import_warnings
        .iter()
        .filter(|w| {
            !matches!(
                w.detail,
                Some(quire_core::diagnostics::WarningDetail::ImportStructureSummary { .. })
            )
        })
        .map(|w| w.message.as_str())
        .collect()
}

pub(super) fn table_cells(block: &Block) -> Vec<Vec<String>> {
    let Block::Table { headers, rows } = block else {
        panic!("expected a table, got {block:?}");
    };
    let cell_text = |cell: &Vec<Inline>| {
        let mut text = String::new();
        for inline in cell {
            inline.plain_text(&mut text);
        }
        text
    };
    std::iter::once(headers)
        .filter(|h| !h.is_empty())
        .chain(rows.iter())
        .map(|row| row.iter().map(cell_text).collect())
        .collect()
}

pub(super) fn block_texts(blocks: &[Block]) -> Vec<String> {
    blocks.iter().map(Block::plain_text).collect()
}

/// Imports a chapter where a reference with `label` points at a footnote that holds
/// `note_html`, and returns the text of the note as the body received it.
pub(super) fn imported_note_text(label: &str, note_html: &str) -> String {
    let body = format!(
        r##"<p>Body text<a id="ref1" epub:type="noteref" href="#fn1">{label}</a>.</p><aside id="fn1" epub:type="footnote">{note_html}</aside>"##
    );
    let blocks = import_chapter_blocks(&body);
    let note = blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { content, .. } => content.iter().find_map(|i| match i {
                Inline::Footnote(note) => Some(note),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no footnote imported for {note_html:?}"));
    let mut text = String::new();
    for inline in note {
        inline.plain_text(&mut text);
    }
    text
}

/// `inlines` with its styling as marks: `_italic_`, `*bold*`, `^raised^`, and `{note}`.
pub(super) fn styled_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        let (open, body, close) = match inline {
            Inline::Text(s) => ("", s.clone(), ""),
            Inline::Emphasis(c) => ("_", styled_text(c), "_"),
            Inline::Strong(c) => ("*", styled_text(c), "*"),
            Inline::Superscript(s) => ("^", s.clone(), "^"),
            Inline::Subscript(s) => ("~", s.clone(), "~"),
            Inline::Footnote(c) => ("{", styled_text(c), "}"),
            Inline::LineBreak => ("", "|".to_string(), ""),
            Inline::Ruby { base, .. } => ("", base.clone(), ""),
        };
        out.push_str(open);
        out.push_str(&body);
        out.push_str(close);
    }
    out
}

/// The `styled_text` of every heading and paragraph in `blocks`.
pub(super) fn styled_blocks(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                Some(styled_text(content))
            }
            _ => None,
        })
        .collect()
}
