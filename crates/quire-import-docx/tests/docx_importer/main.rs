mod book_layout;
mod generated;

use std::io::{Cursor, Write};

use quire_core::diagnostics::{ImportSplitRule, WarningDetail};
use quire_core::importer::{Importer, ImporterRegistry, StructurePolicy};
use quire_core::model::{
    AssetId, Block, Inline, LiteraryNode, NodeKind, PageDirection, SourceFormat, TextAlign, Work,
};
use quire_import_docx::DocxImporter;
use zip::write::SimpleFileOptions;

const TRANS_OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const TRANS_CORE_REL: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
const TRANS_STYLES_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const TRANS_NUMBERING_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const TRANS_FOOTNOTES_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
const TRANS_ENDNOTES_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes";
const TRANS_COMMENTS_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
const TRANS_HEADER_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const TRANS_FOOTER_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
const TRANS_IMAGE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const TRANS_HYPERLINK_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

const STRICT_OFFICE_REL: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const STRICT_STYLES_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/styles";
const STRICT_NUMBERING_REL: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/numbering";
const STRICT_IMAGE_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/image";

/// Valid 1x1 RGB PNG for image extraction tests.
fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([12, 34, 56]));
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode 2x2 png");
    out
}

struct DocxBuilder {
    entries: Vec<(String, Vec<u8>)>,
    root_rels: Vec<(String, String, String, bool)>,
    doc_rels: Vec<(String, String, String, bool)>,
    strict: bool,
}

impl DocxBuilder {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            root_rels: Vec::new(),
            doc_rels: Vec::new(),
            strict: false,
        }
    }

    fn strict() -> Self {
        let mut b = Self::new();
        b.strict = true;
        b
    }

    fn add_entry(&mut self, path: &str, bytes: impl Into<Vec<u8>>) -> &mut Self {
        self.entries.push((path.to_string(), bytes.into()));
        self
    }

    fn add_root_rel(&mut self, id: &str, ty: &str, target: &str) -> &mut Self {
        self.root_rels
            .push((id.to_string(), ty.to_string(), target.to_string(), false));
        self
    }

    fn add_doc_rel(&mut self, id: &str, ty: &str, target: &str, external: bool) -> &mut Self {
        self.doc_rels
            .push((id.to_string(), ty.to_string(), target.to_string(), external));
        self
    }

    fn set_core_props(
        &mut self,
        title: Option<&str>,
        creator: Option<&str>,
        lang: Option<&str>,
    ) -> &mut Self {
        let mut xml = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">"#,
        );
        if let Some(t) = title {
            xml.push_str(&format!("<dc:title>{t}</dc:title>"));
        }
        if let Some(c) = creator {
            xml.push_str(&format!("<dc:creator>{c}</dc:creator>"));
        }
        if let Some(l) = lang {
            xml.push_str(&format!("<dc:language>{l}</dc:language>"));
        }
        xml.push_str("</cp:coreProperties>");
        self.add_entry("docProps/core.xml", xml.into_bytes());
        self.add_root_rel("rCore", TRANS_CORE_REL, "docProps/core.xml");
        self
    }

    fn set_styles(&mut self, styles_inner: &str) -> &mut Self {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
{styles_inner}
</w:styles>"#
        );
        self.add_entry("word/styles.xml", xml.into_bytes());
        let rel = if self.strict {
            STRICT_STYLES_REL
        } else {
            TRANS_STYLES_REL
        };
        self.add_doc_rel("rStyles", rel, "styles.xml", false);
        self
    }

    fn set_numbering(&mut self, numbering_inner: &str) -> &mut Self {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
{numbering_inner}
</w:numbering>"#
        );
        self.add_entry("word/numbering.xml", xml.into_bytes());
        let rel = if self.strict {
            STRICT_NUMBERING_REL
        } else {
            TRANS_NUMBERING_REL
        };
        self.add_doc_rel("rNum", rel, "numbering.xml", false);
        self
    }

    fn build_with_body(mut self, body_xml: &str) -> Vec<u8> {
        let doc_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document
  xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
  xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
  xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
  xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
  xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
  xmlns:v="urn:schemas-microsoft-com:vml"
  xmlns:o="urn:schemas-microsoft-com:office:office"
  xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
  xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
  xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <w:body>
    {body_xml}
  </w:body>
</w:document>"#
        );
        let office_rel = if self.strict {
            STRICT_OFFICE_REL
        } else {
            TRANS_OFFICE_REL
        };
        if !self.root_rels.iter().any(|(_, ty, _, _)| ty == office_rel) {
            self.add_root_rel("rId1", office_rel, "word/document.xml");
        }
        self.add_entry("word/document.xml", doc_xml.into_bytes());

        let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="emf" ContentType="image/x-emf"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
        self.add_entry("[Content_Types].xml", content_types.as_bytes().to_vec());
        self.add_entry("_rels/.rels", render_rels(&self.root_rels).into_bytes());
        if !self.doc_rels.is_empty() {
            self.add_entry(
                "word/_rels/document.xml.rels",
                render_rels(&self.doc_rels).into_bytes(),
            );
        }

        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in self.entries {
                zw.start_file(name, opts).expect("start_file");
                zw.write_all(&data).expect("write");
            }
            zw.finish().expect("finish zip");
        }
        cursor.into_inner()
    }
}

fn render_rels(rels: &[(String, String, String, bool)]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, ty, target, external) in rels {
        if *external {
            xml.push_str(&format!(
                r#"<Relationship Id="{id}" Type="{ty}" Target="{target}" TargetMode="External"/>"#
            ));
        } else {
            xml.push_str(&format!(
                r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#
            ));
        }
    }
    xml.push_str("</Relationships>");
    xml
}

fn standard_styles_xml() -> &'static str {
    r#"
    <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
      <w:name w:val="Normal"/>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Heading1">
      <w:name w:val="heading 1"/>
      <w:pPr><w:outlineLvl w:val="0"/></w:pPr>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Heading2">
      <w:name w:val="heading 2"/>
      <w:pPr><w:outlineLvl w:val="1"/></w:pPr>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Heading3">
      <w:name w:val="heading 3"/>
      <w:pPr><w:outlineLvl w:val="2"/></w:pPr>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Heading4">
      <w:name w:val="heading 4"/>
      <w:pPr><w:outlineLvl w:val="3"/></w:pPr>
    </w:style>
    <w:style w:type="paragraph" w:styleId="BoldPara">
      <w:name w:val="BoldPara"/>
      <w:rPr><w:b/></w:rPr>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Quote">
      <w:name w:val="Quote"/>
    </w:style>
    <w:style w:type="paragraph" w:styleId="Caption">
      <w:name w:val="caption"/>
    </w:style>
    "#
}

fn collect_plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => out.push_str(t),
            Inline::Emphasis(c) | Inline::Strong(c) => out.push_str(&collect_plain(c)),
            Inline::Ruby { base, annotation } => {
                out.push_str(base);
                out.push('(');
                out.push_str(annotation);
                out.push(')');
            }
            Inline::Footnote(c) => {
                out.push('[');
                out.push_str(&collect_plain(c));
                out.push(']');
            }
            Inline::LineBreak => out.push('\n'),
        }
    }
    out
}

#[test]
fn golden_1_word_standard_formatting_notes_images_rtl_and_alignment() {
    let mut b = DocxBuilder::new();
    b.set_core_props(
        Some("The Standard Novel"),
        Some("Jane Author"),
        Some("en-US"),
    );
    b.set_styles(standard_styles_xml());
    b.add_entry("word/media/plate1.png", tiny_png());
    b.add_doc_rel("rImg1", TRANS_IMAGE_REL, "media/plate1.png", false);
    b.add_doc_rel(
        "rExt1",
        TRANS_HYPERLINK_REL,
        "https://example.org/ref",
        true,
    );

    // Footnotes + endnotes with Word separator entries (-1 and 0) that must be ignored.
    let footnotes_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:t>---</w:t></w:r></w:p></w:footnote>
  <w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:t>---</w:t></w:r></w:p></w:footnote>
  <w:footnote w:id="1">
    <w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>First footnote body.</w:t></w:r></w:p>
  </w:footnote>
</w:footnotes>"#;
    b.add_entry("word/footnotes.xml", footnotes_xml.as_bytes().to_vec());
    b.add_doc_rel("rFn", TRANS_FOOTNOTES_REL, "footnotes.xml", false);

    let endnotes_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:t>---</w:t></w:r></w:p></w:endnote>
  <w:endnote w:id="2">
    <w:p><w:r><w:endnoteRef/></w:r><w:r><w:t>Endnote citation.</w:t></w:r></w:p>
  </w:endnote>
</w:endnotes>"#;
    b.add_entry("word/endnotes.xml", endnotes_xml.as_bytes().to_vec());
    b.add_doc_rel("rEn", TRANS_ENDNOTES_REL, "endnotes.xml", false);

    let body = r#"
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>

    <!-- Drop cap frame merged onto next prose paragraph -->
    <w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3"/></w:pPr><w:r><w:t>I</w:t></w:r></w:p>
    <w:p><w:pPr><w:jc w:val="left"/></w:pPr>
      <w:r><w:t>n the </w:t></w:r>
      <w:r><w:t>beginning</w:t></w:r>
      <w:r><w:t xml:space="preserve">, </w:t></w:r>
      <w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDDEN_SECRET</w:t></w:r>
      <w:r><w:rPr><w:webHidden/></w:rPr><w:t>visible print</w:t></w:r>
      <w:r><w:t xml:space="preserve"> </w:t></w:r>
      <w:r><w:rPr><w:caps/></w:rPr><w:t>loud</w:t></w:r>
      <w:r><w:t xml:space="preserve"> </w:t></w:r>
      <w:r><w:rPr><w:strike/></w:rPr><w:t>crossed</w:t></w:r>
      <w:r><w:t xml:space="preserve"> co</w:t><w:noBreakHyphen/><w:t>op</w:t><w:softHyphen/><w:t>erate</w:t></w:r>
      <w:r><w:sym w:font="Symbol" w:char="F061"/></w:r>
      <w:r><w:footnoteReference w:id="1"/></w:r>
      <w:r><w:endnoteReference w:id="2"/></w:r>
    </w:p>

    <!-- Toggle negation: BoldPara sets bold, direct w:b w:val="0" cancels it -->
    <w:p><w:pPr><w:pStyle w:val="BoldPara"/><w:jc w:val="left"/></w:pPr>
      <w:r><w:t>Bold part </w:t></w:r>
      <w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>plain part</w:t></w:r>
    </w:p>

    <!-- Centered epigraph (must keep Center while dominant left-aligned prose resets to Default) -->
    <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>An epigraph.</w:t></w:r></w:p>

    <!-- Extra left-aligned prose so left is dominant, plus firstLine indent NOT treated as blockquote -->
    <w:p><w:pPr><w:jc w:val="left"/><w:ind w:firstLine="720"/></w:pPr><w:r><w:t>Normal indented prose paragraph.</w:t></w:r></w:p>
    <w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Another normal left-aligned paragraph.</w:t></w:r></w:p>
    <w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Third left-aligned paragraph.</w:t></w:r></w:p>

    <!-- Quote style + conservative left/right indent blockquote -->
    <w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr><w:r><w:t>Styled quote.</w:t></w:r></w:p>
    <w:p><w:pPr><w:ind w:left="720" w:right="720"/></w:pPr><w:r><w:t>Indented quote.</w:t></w:r></w:p>

    <!-- Transparent wrappers: SDT + external hyperlink + internal bookmark hyperlink -->
    <w:sdt><w:sdtContent>
      <w:p><w:pPr><w:jc w:val="left"/></w:pPr>
        <w:hyperlink r:id="rExt1"><w:r><w:t>External link</w:t></w:r></w:hyperlink>
        <w:r><w:t xml:space="preserve"> and </w:t></w:r>
        <w:hyperlink w:anchor="sec1"><w:r><w:t>internal jump</w:t></w:r></w:hyperlink>
      </w:p>
    </w:sdtContent></w:sdt>

    <!-- Inline image + Caption attachment -->
    <w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Plate" descr="Mountain Plate"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rImg1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr><w:r><w:t>Figure 1: The Mountain.</w:t></w:r></w:p>

    <!-- Nested subheadings H2, H3, H4 inside Chapter One -->
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Section A</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr><w:r><w:t>Subsection A.1</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading4"/></w:pPr><w:r><w:t>Sub-subsection A.1.1</w:t></w:r></w:p>

    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
    <w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Closing words &amp; entities &#x2019;ok.</w:t></w:r></w:p>
    "#;

    let bytes = b.build_with_body(body);
    let importer = DocxImporter;
    assert!(importer.can_import("novel.docx", &bytes));
    let work = importer.import(&bytes).expect("import standard docx");

    assert_eq!(work.source_format, Some(SourceFormat::Docx));
    assert_eq!(work.metadata.title, "The Standard Novel");
    assert_eq!(work.metadata.authors, vec!["Jane Author".to_string()]);
    assert_eq!(work.metadata.language.as_deref(), Some("en-US"));
    assert_eq!(work.tree.len(), 2);
    assert_eq!(work.tree[0].title, "Chapter One");
    assert_eq!(work.tree[1].title, "Chapter Two");

    let ch1 = &work.tree[0];
    // First block has merged drop cap, visible print (webHidden), NO vanish text, ALL CAPS,
    // strikethrough, non-breaking + soft hyphen, Symbol alpha (α), footnote + endnote!
    let first_text = match &ch1.blocks[0] {
        Block::Paragraph { content, align } => {
            assert_eq!(*align, None, "dominant left alignment suppressed");
            assert!(
                content
                    .iter()
                    .filter(|i| matches!(i, Inline::Footnote(_)))
                    .count()
                    == 2,
                "expected both footnote and endnote in {content:?}"
            );
            collect_plain(content)
        }
        other => panic!("expected paragraph, got {other:?}"),
    };
    assert!(
        first_text.starts_with("In the beginning"),
        "got {first_text:?}"
    );
    assert!(!first_text.contains("HIDDEN_SECRET"));
    assert!(first_text.contains("visible print"));
    assert!(first_text.contains("loud"));
    assert!(first_text.contains("crossed"));
    assert!(first_text.contains("co\u{2011}operate"));
    assert!(
        first_text.contains('α'),
        "Symbol F061 should map to α: {first_text:?}"
    );
    assert!(first_text.contains("[First footnote body.]"));
    assert!(first_text.contains("[Endnote citation.]"));

    // Toggle negation: BoldPara + w:b="0" produces [Strong("Bold part "), Text("plain part")]
    match &ch1.blocks[1] {
        Block::Paragraph { content, .. } => {
            assert!(matches!(content.first(), Some(Inline::Strong(_))));
            assert!(matches!(content.last(), Some(Inline::Text(t)) if t == "plain part"));
        }
        other => panic!("expected toggle-negation paragraph, got {other:?}"),
    }

    // Centered epigraph preserves Center alignment.
    assert!(
        ch1.blocks.iter().any(|blk| matches!(
            blk,
            Block::Paragraph {
                align: Some(TextAlign::Center),
                ..
            }
        )),
        "centered epigraph must retain TextAlign::Center"
    );

    // Blockquotes: both styled Quote and conservative left+right indent coalesce into a
    // 2-paragraph Block::BlockQuote, while firstLine indent stays a normal Paragraph.
    let quotes: Vec<&Vec<Block>> = ch1
        .blocks
        .iter()
        .filter_map(|blk| match blk {
            Block::BlockQuote(inner) => Some(inner),
            _ => None,
        })
        .collect();
    assert_eq!(
        quotes.len(),
        1,
        "adjacent quote paragraphs coalesce cleanly"
    );
    assert_eq!(
        quotes[0].len(),
        2,
        "both Quote style and indented quote captured"
    );

    // Image + attached Caption.
    assert_eq!(work.assets.len(), 1);
    assert!(ch1.blocks.iter().any(|blk| matches!(
        blk,
        Block::Image { alt, caption: Some(cap), .. }
            if alt == "Mountain Plate" && cap == "Figure 1: The Mountain."
    )));

    // Canonical Block::Heading levels (2, 3, 4) inside Chapter One.
    let heading_levels: Vec<u8> = ch1
        .blocks
        .iter()
        .filter_map(|blk| match blk {
            Block::Heading { level, .. } => Some(*level),
            _ => None,
        })
        .collect();
    assert_eq!(heading_levels, vec![2, 3, 4]);

    // Entities decoded properly in Chapter Two.
    let ch2_text = match &work.tree[1].blocks[0] {
        Block::Paragraph { content, .. } => collect_plain(content),
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(ch2_text, "Closing words & entities \u{2019}ok.");

    // Diagnostics check: DropCapsFlattened, TextCasingFlattened, StrikethroughFlattened,
    // HiddenTextOmitted, and LinksStripped == 1 (only external hyperlink, NOT internal bookmark!).
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxDropCapsFlattened { count: 1 })
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxTextCasingFlattened { count: 1 })
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxStrikethroughFlattened { count: 1 })
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxHiddenTextOmitted { count: 1 })
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxLinksStripped { count: 1 })
    )));

    // Also verify RTL via `w:sectPr/w:bidi` + `w:dir`/`w:bdo`.
    let mut rtl_b = DocxBuilder::new();
    rtl_b.set_styles(standard_styles_xml());
    let rtl_bytes = rtl_b.build_with_body(
        r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/><w:bidi/></w:pPr><w:r><w:t>الفصل الأول</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi/></w:pPr><w:dir w:val="rtl"><w:bdo w:val="rtl"><w:r><w:t>مرحبا</w:t></w:r></w:bdo></w:dir></w:p>
        <w:sectPr><w:bidi/></w:sectPr>
        "#,
    );
    let rtl_work = importer.import(&rtl_bytes).expect("rtl docx");
    assert_eq!(rtl_work.source_page_direction, Some(PageDirection::Rtl));
}

#[test]
fn golden_2_word_fields_autonum_strict_ooxml_opc_rels_and_vba_macros() {
    let mut b = DocxBuilder::strict();
    b.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="Heading1">
          <w:name w:val="heading 1"/>
          <w:pPr><w:outlineLvl w:val="0"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ListBullet">
          <w:name w:val="List Bullet"/>
          <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ListNumber">
          <w:name w:val="List Number"/>
          <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr>
        </w:style>
        "#,
    );
    b.set_numbering(
        r#"
        <w:abstractNum w:abstractNumId="10">
          <w:lvl w:ilvl="0">
            <w:start w:val="1"/>
            <w:numFmt w:val="decimal"/>
            <w:lvlText w:val="Chapter %1"/>
          </w:lvl>
        </w:abstractNum>
        <w:abstractNum w:abstractNumId="20">
          <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
        </w:abstractNum>
        <w:abstractNum w:abstractNumId="30">
          <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
        </w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="10"/></w:num>
        <w:num w:numId="2"><w:abstractNumId w:val="20"/></w:num>
        <w:num w:numId="3">
          <w:abstractNumId w:val="30"/>
          <w:lvlOverride w:ilvl="0">
            <w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
          </w:lvlOverride>
        </w:num>
        "#,
    );
    // Valid OPC target with leading slash `/word/media/pic.png` and valid `../customXml/item1.xml`.
    b.add_entry("word/media/pic.png", tiny_png());
    b.add_entry("customXml/item1.xml", b"<meta/>".to_vec());
    b.add_entry("word/vbaProject.bin", b"FAKE_VBA".to_vec());
    b.add_doc_rel("rSlashImg", STRICT_IMAGE_REL, "/word/media/pic.png", false);
    b.add_doc_rel(
        "rCustom",
        "http://purl.oclc.org/ooxml/officeDocument/relationships/customXml",
        "../customXml/item1.xml",
        false,
    );

    let body = r#"
    <!-- Multi-paragraph TOC field must be completely dropped with ZERO junk TOC chapter -->
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText> TOC \o "1-3" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>Table of Contents Junk</w:t></w:r>
    </w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>TOC Entry Heading</w:t></w:r></w:p>
    <w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>

    <!-- Auto-numbered Heading 1 with empty text -> "Chapter 1" -->
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
    <w:p>
      <w:r><w:t>See </w:t></w:r>
      <w:fldSimple w:instr=" REF ch2 "><w:r><w:t>Chapter 2</w:t></w:r></w:fldSimple>
      <w:r><w:t> on page </w:t></w:r>
      <w:fldSimple w:instr=" PAGE "><w:r><w:t>42</w:t></w:r></w:fldSimple>
      <w:r><w:t> and visit </w:t></w:r>
      <w:fldSimple w:instr=" HYPERLINK &quot;https://quire.example&quot; "><w:r><w:t>Quire</w:t></w:r></w:fldSimple>
      <w:r><w:t>.</w:t></w:r>
    </w:p>
    <!-- Style-inherited bullet list with duplicated manual bullet stripped -->
    <w:p><w:pPr><w:pStyle w:val="ListBullet"/></w:pPr><w:r><w:t>• First bullet</w:t></w:r></w:p>
    <!-- Style-inherited numbered list whose abstractNum was bullet, overridden via w:lvlOverride to decimal! -->
    <w:p><w:pPr><w:pStyle w:val="ListNumber"/></w:pPr><w:r><w:t>Ordered via override</w:t></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><wp:docPr id="2" name="StrictPic"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rSlashImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>

    <!-- Auto-numbered Heading 1 with text -> "Chapter 2: Dawn" -->
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Dawn</w:t></w:r></w:p>
    <w:p><w:r><w:t>Second chapter body.</w:t></w:r></w:p>
    "#;

    let bytes = b.build_with_body(body);
    let work = DocxImporter.import(&bytes).expect("import strict docx");

    assert_eq!(work.tree.len(), 2, "TOC must NOT create a junk chapter");
    assert_eq!(work.tree[0].title, "Chapter 1");
    assert_eq!(work.tree[1].title, "Chapter 2 Dawn");

    // Check flattened REF & HYPERLINK visible text and omitted PAGE ("42" dropped).
    let p_text = match &work.tree[0].blocks[0] {
        Block::Paragraph { content, .. } => collect_plain(content),
        other => panic!("unexpected {other:?}"),
    };
    assert!(
        p_text.contains("Chapter 2"),
        "REF text preserved: {p_text:?}"
    );
    assert!(
        p_text.contains("Quire"),
        "HYPERLINK text preserved: {p_text:?}"
    );
    assert!(!p_text.contains("42"), "PAGE field dropped: {p_text:?}");

    // Check unordered bullet list (stripped "• ") and ordered list (from w:lvlOverride).
    assert!(work.tree[0].blocks.iter().any(|blk| matches!(
        blk,
        Block::List { ordered: false, items, .. } if collect_plain(&items[0]) == "First bullet"
    )));
    assert!(work.tree[0].blocks.iter().any(|blk| matches!(
        blk,
        Block::List { ordered: true, items, .. } if collect_plain(&items[0]) == "Ordered via override"
    )));
    // Leading-slash `/word/media/pic.png` resolved cleanly under Strict OOXML!
    assert_eq!(work.assets.len(), 1);

    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxFieldsOmitted { count }) if count >= 2
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxFieldsFlattened { count: 1 })
    )));
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxLinksStripped { count: 1 })
    )));
    assert!(
        work.structured_import_warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::DocxMacrosIgnored)))
    );
}

#[test]
fn golden_3_google_docs_libreoffice_prose_guard_alt_content_tables_and_diagnostics() {
    // 3A. Clean two-tier Parts (H1) + Chapters (H2) with localized style inheriting outlineLvl.
    let mut parts_b = DocxBuilder::new();
    parts_b.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="BaseH1">
          <w:name w:val="BaseH1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Ueberschrift1">
          <w:name w:val="Überschrift 1"/><w:basedOn w:val="BaseH1"/>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Ueberschrift2">
          <w:name w:val="Überschrift 2"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr>
        </w:style>
        "#,
    );
    let parts_bytes = parts_b.build_with_body(
        r#"
        <w:p><w:pPr><w:pStyle w:val="Ueberschrift1"/></w:pPr><w:r><w:t>Teil I</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Ueberschrift2"/></w:pPr><w:r><w:t>Kapitel 1</w:t></w:r></w:p>
        <w:p><w:r><w:t>Eins.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Ueberschrift1"/></w:pPr><w:r><w:t>Teil II</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Ueberschrift2"/></w:pPr><w:r><w:t>Kapitel 2</w:t></w:r></w:p>
        <w:p><w:r><w:t>Zwei.</w:t></w:r></w:p>
        "#,
    );
    let parts_work = DocxImporter.import(&parts_bytes).expect("parts docx");
    assert_eq!(parts_work.tree.len(), 2);
    assert_eq!(parts_work.tree[0].kind, NodeKind::Part);
    assert_eq!(parts_work.tree[0].children[0].kind, NodeKind::Chapter);
    assert!(
        parts_work
            .structured_import_warnings
            .iter()
            .any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportStructureSummary {
                    split_rule: ImportSplitRule::DocxPartsAndChapters,
                    ..
                })
            ))
    );

    // 3B. Prose guard: H1 WITH direct prose AND H2 subheadings must NOT shatter into Parts!
    let mut flat_b = DocxBuilder::new();
    flat_b.set_styles(standard_styles_xml());
    let flat_bytes = flat_b.build_with_body(
        r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
        <w:p><w:r><w:t>Intro prose directly under H1.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Scene A</w:t></w:r></w:p>
        <w:p><w:r><w:t>Scene A body.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Scene B</w:t></w:r></w:p>
        <w:p><w:r><w:t>Scene B body.</w:t></w:r></w:p>
        "#,
    );
    let flat_work = DocxImporter
        .import(&flat_bytes)
        .expect("prose-guarded flat docx");
    assert_eq!(flat_work.tree.len(), 2);
    assert_eq!(flat_work.tree[0].kind, NodeKind::Chapter);
    assert_eq!(flat_work.tree[1].kind, NodeKind::Chapter);
    assert!(
        flat_work.tree[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Heading { level: 2, .. }))
    );

    // 3C. Zero-heading `.docx` (with bold/large/centered fake heading -> ZERO Invisible Magic DA-09!).
    let mut no_h_b = DocxBuilder::new();
    no_h_b.set_styles(standard_styles_xml());
    let no_h_bytes = no_h_b.build_with_body(
        r#"
        <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr><w:t>Chapter 1</w:t></w:r></w:p>
        <w:p><w:r><w:t>Plain body text without heading styles.</w:t></w:r></w:p>
        "#,
    );
    let no_h_work = DocxImporter.import(&no_h_bytes).expect("no-headings docx");
    assert_eq!(no_h_work.tree.len(), 1);
    assert!(
        no_h_work
            .structured_import_warnings
            .iter()
            .any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportNoHeadingsSingleChapter {
                    format: SourceFormat::Docx
                })
            ))
    );

    // 3D. Full construct & diagnostic matrix: AlternateContent dedupe, floating anchor, nested list,
    // wide/merged/nested tables, scene breaks (pBdr + o:hr + text), ruby, track changes,
    // textbox dropped, shapes, charts, equations, comments, headers/footers, EMF media.
    let mut rich = DocxBuilder::new();
    rich.set_styles(standard_styles_xml());
    rich.set_numbering(
        r#"
        <w:abstractNum w:abstractNumId="1">
          <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
          <w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="◦"/></w:lvl>
        </w:abstractNum>
        <w:num w:numId="5"><w:abstractNumId w:val="1"/></w:num>
        "#,
    );
    rich.add_entry("word/media/img.png", tiny_png());
    rich.add_entry("word/media/vec.emf", b"EMF_BYTES".to_vec());
    rich.add_entry(
        "word/comments.xml",
        br#"<?xml version="1.0"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0"><w:p><w:r><w:t>Nice line</w:t></w:r></w:p></w:comment></w:comments>"#.to_vec(),
    );
    rich.add_entry(
        "word/header1.xml",
        br#"<?xml version="1.0"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Running Header</w:t></w:r></w:p></w:hdr>"#.to_vec(),
    );
    rich.add_entry(
        "word/footer1.xml",
        br#"<?xml version="1.0"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Page 1</w:t></w:r></w:p></w:ftr>"#.to_vec(),
    );
    rich.add_doc_rel("rImg", TRANS_IMAGE_REL, "media/img.png", false);
    rich.add_doc_rel("rEmf", TRANS_IMAGE_REL, "media/vec.emf", false);
    rich.add_doc_rel("rCom", TRANS_COMMENTS_REL, "comments.xml", false);
    rich.add_doc_rel("rHdr", TRANS_HEADER_REL, "header1.xml", false);
    rich.add_doc_rel("rFtr", TRANS_FOOTER_REL, "footer1.xml", false);

    // Build a 66-column table row to verify MAX_TABLE_COLUMNS = 64 cap + DocxWideTableTruncated.
    let mut wide_cells = String::new();
    for i in 0..66 {
        wide_cells.push_str(&format!(
            "<w:tc><w:p><w:r><w:t>c{i}</w:t></w:r></w:p></w:tc>"
        ));
    }

    let body = format!(
        r#"
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Everything</w:t></w:r></w:p>

    <!-- mc:AlternateContent with Choice drawing + Fallback VML imagedata -> ONLY 1 image emitted -->
    <w:p><w:r><mc:AlternateContent>
      <mc:Choice Requires="wps"><w:drawing><wp:anchor><wp:docPr id="1" name="Float" descr="Floating"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice>
      <mc:Fallback><w:pict><v:shape><v:imagedata r:id="rImg"/></v:shape></w:pict></mc:Fallback>
    </mc:AlternateContent></w:r></w:p>

    <!-- Unsupported EMF media -->
    <w:p><w:r><w:drawing><wp:inline><wp:docPr id="2" name="Emf"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rEmf"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>

    <!-- Textbox dropped, vector shape omitted, chart omitted -->
    <w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>Callout box</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><wps:wsp/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><c:chart/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>

    <!-- Track changes, Ruby, Equation -->
    <w:p>
      <w:ins w:id="1"><w:r><w:t>Added </w:t></w:r></w:ins>
      <w:del w:id="2"><w:r><w:delText>Removed </w:delText></w:r></w:del>
      <w:moveTo w:id="3"><w:r><w:t>Moved </w:t></w:r></w:moveTo>
      <w:moveFrom w:id="4"><w:r><w:t>OldLoc </w:t></w:r></w:moveFrom>
      <w:r><w:ruby><w:rt><w:r><w:t>かんじ</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>漢字</w:t></w:r></w:rubyBase></w:ruby></w:r>
      <m:oMath><m:r><m:t>E=mc^2</m:t></m:r></m:oMath>
    </w:p>

    <!-- Nested list -->
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>Top</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>Nested</w:t></w:r></w:p>

    <!-- Scene breaks: pBdr, o:hr="t", and text "* * *" -->
    <w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6"/></w:pBdr></w:pPr></w:p>
    <w:p><w:r><w:pict><v:rect o:hr="t"/></w:pict></w:r></w:p>
    <w:p><w:r><w:t>* * *</w:t></w:r></w:p>

    <!-- Table with merge + nested table -->
    <w:tbl>
      <w:tr><w:trPr><w:tblHeader/></w:trPr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Header</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Cell 1</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:tc>
        <w:tc><w:p><w:r><w:t>Cell 2</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>

    <!-- Wide 66-column table truncated to 64 -->
    <w:tbl><w:tr>{wide_cells}</w:tr></w:tbl>
    "#
    );

    let rich_work = DocxImporter
        .import(&rich.build_with_body(&body))
        .expect("import rich docx");

    let blocks = &rich_work.tree[0].blocks;
    // AlternateContent emitted ONLY 1 image (not 2!).
    let image_count = blocks
        .iter()
        .filter(|b| matches!(b, Block::Image { .. }))
        .count();
    assert_eq!(
        image_count, 1,
        "mc:AlternateContent must not duplicate image"
    );

    // Track changes + ruby + equation paragraph.
    let tc_para = blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { content, .. } if collect_plain(content).contains("Added") => {
                Some(collect_plain(content))
            }
            _ => None,
        })
        .expect("track changes paragraph");
    assert!(tc_para.contains("Added"));
    assert!(tc_para.contains("Moved"));
    assert!(!tc_para.contains("Removed"));
    assert!(!tc_para.contains("OldLoc"));
    assert!(tc_para.contains("漢字(かんじ)"));
    assert!(tc_para.contains("E=mc^2"));
    assert!(!tc_para.contains("Callout box"));

    // 3 scene breaks (pBdr, o:hr, * * *).
    let sb_count = blocks
        .iter()
        .filter(|b| matches!(b, Block::SceneBreak))
        .count();
    assert_eq!(sb_count, 3);

    // Wide table truncated to 64 columns.
    let wide_table = blocks
        .iter()
        .rev()
        .find_map(|b| match b {
            Block::Table { rows, .. } => Some(rows),
            _ => None,
        })
        .expect("wide table");
    assert_eq!(wide_table[0].len(), 64);

    // Verify all expected diagnostics fired.
    let details: Vec<&WarningDetail> = rich_work
        .structured_import_warnings
        .iter()
        .filter_map(|w| w.detail.as_ref())
        .collect();
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxFloatingImagesInlined { count: 1 }))
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxUnsupportedMedia { count: 1, .. }))
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxTextBoxesDropped { count: 1 }))
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxShapesOmitted { count } if *count >= 2))
    );
    assert!(details.iter().any(|d| matches!(
        d,
        WarningDetail::DocxTrackChangesResolved {
            insertions: 2,
            deletions: 2
        }
    )));
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxEquationsFlattened { count: 1 }))
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxNestedListsFlattened { count: 1 }))
    );
    assert!(
        details.iter().any(
            |d| matches!(d, WarningDetail::DocxComplexTablesSimplified { count } if *count >= 2)
        )
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxCommentsOmitted { count: 1 }))
    );
    assert!(
        details
            .iter()
            .any(|d| matches!(d, WarningDetail::DocxHeadersFootersOmitted { count: 2 }))
    );
}

#[test]
fn golden_4_adversarial_docx_security_and_sniff_rejections() {
    // 4A. OPC `.rels` path traversal (`../../etc/passwd`) rejected cleanly.
    let mut trav = DocxBuilder::new();
    trav.add_doc_rel("rEvil", TRANS_STYLES_REL, "../../etc/passwd", false);
    let trav_bytes = trav.build_with_body("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>");
    let err = DocxImporter.import(&trav_bytes).unwrap_err();
    assert!(
        err.to_string().to_ascii_lowercase().contains("escape")
            || err.to_string().to_ascii_lowercase().contains("path")
            || err.to_string().to_ascii_lowercase().contains("invalid"),
        "expected path traversal rejection, got {err}"
    );

    // 4B. External `TargetMode="External"` image SSRF probe -> never fetched, emits ImportRemoteImageOmitted.
    let mut ssrf = DocxBuilder::new();
    ssrf.add_doc_rel(
        "rSsrf",
        TRANS_IMAGE_REL,
        "http://127.0.0.1:9999/secret.png",
        true,
    );
    let ssrf_bytes = ssrf.build_with_body(
        r#"<w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:link="rSsrf"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
        <w:p><w:r><w:t>Safe prose.</w:t></w:r></w:p>"#,
    );
    let ssrf_work = DocxImporter
        .import(&ssrf_bytes)
        .expect("ssrf docx imports safely");
    assert!(ssrf_work.assets.is_empty());
    assert!(
        ssrf_work
            .structured_import_warnings
            .iter()
            .any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportRemoteImageOmitted { .. })
            ))
    );

    // 4C. Circular `w:basedOn` (A -> B -> A) terminates cleanly without hang or panic.
    let mut cyc = DocxBuilder::new();
    cyc.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="StyleA"><w:basedOn w:val="StyleB"/></w:style>
        <w:style w:type="paragraph" w:styleId="StyleB"><w:basedOn w:val="StyleA"/></w:style>
        "#,
    );
    let cyc_bytes = cyc.build_with_body(
        r#"<w:p><w:pPr><w:pStyle w:val="StyleA"/></w:pPr><w:r><w:t>Cycle safe.</w:t></w:r></w:p>"#,
    );
    let cyc_work = DocxImporter.import(&cyc_bytes).expect("cycle terminates");
    assert_eq!(cyc_work.tree.len(), 1);

    // 4D. Deep XML nesting (> 256) rejected cleanly.
    let mut nested = String::new();
    for _ in 0..300 {
        nested.push_str("<w:sdt><w:sdtContent>");
    }
    nested.push_str("<w:p><w:r><w:t>Deep</w:t></w:r></w:p>");
    for _ in 0..300 {
        nested.push_str("</w:sdtContent></w:sdt>");
    }
    let deep_bytes = DocxBuilder::new().build_with_body(&nested);
    assert!(
        DocxImporter.import(&deep_bytes).is_err(),
        "depth 300 must fail"
    );

    // 4E. Zip bomb (highly compressed > 64 MiB word/document.xml) rejected by ZipBudget.
    let chunk = "A".repeat(65_536);
    let mut bomb_body = String::with_capacity(65 * 1024 * 1024 + 64);
    bomb_body.push_str("<w:p><w:r><w:t>");
    for _ in 0..1040 {
        bomb_body.push_str(&chunk);
    }
    bomb_body.push_str("</w:t></w:r></w:p>");
    let bomb_bytes = DocxBuilder::new().build_with_body(&bomb_body);
    assert!(
        bomb_bytes.len() < 512 * 1024,
        "zip bomb should compress small"
    );
    assert!(
        DocxImporter.import(&bomb_bytes).is_err(),
        "oversized document.xml must fail"
    );

    // 4E-bis. Synthetic 1M-entry ZIP64 EOCD bomb rejected pre-decompression.
    let mut eocd_bomb = Vec::new();
    // Minimal PK local header + ZIP64 EOCD claiming 1,000,000 entries + EOCD locator + EOCD.
    eocd_bomb.extend_from_slice(b"PK\x03\x04");
    eocd_bomb.extend_from_slice(&[0u8; 26]);
    let z64_offset = eocd_bomb.len() as u64;
    eocd_bomb.extend_from_slice(&0x0606_4b50u32.to_le_bytes()); // ZIP64 EOCD sig
    eocd_bomb.extend_from_slice(&44u64.to_le_bytes()); // size of remaining record
    eocd_bomb.extend_from_slice(&45u16.to_le_bytes()); // version made by
    eocd_bomb.extend_from_slice(&45u16.to_le_bytes()); // version needed
    eocd_bomb.extend_from_slice(&0u32.to_le_bytes()); // disk number
    eocd_bomb.extend_from_slice(&0u32.to_le_bytes()); // disk with cd
    eocd_bomb.extend_from_slice(&1_000_000u64.to_le_bytes()); // entries on disk
    eocd_bomb.extend_from_slice(&1_000_000u64.to_le_bytes()); // total entries
    eocd_bomb.extend_from_slice(&0u64.to_le_bytes()); // cd size
    eocd_bomb.extend_from_slice(&0u64.to_le_bytes()); // cd offset
    eocd_bomb.extend_from_slice(&0x0706_4b50u32.to_le_bytes()); // ZIP64 EOCD locator
    eocd_bomb.extend_from_slice(&0u32.to_le_bytes()); // disk
    eocd_bomb.extend_from_slice(&z64_offset.to_le_bytes()); // z64 offset
    eocd_bomb.extend_from_slice(&1u32.to_le_bytes()); // total disks
    eocd_bomb.extend_from_slice(&0x0605_4b50u32.to_le_bytes()); // EOCD sig
    eocd_bomb.extend_from_slice(&0u16.to_le_bytes());
    eocd_bomb.extend_from_slice(&0u16.to_le_bytes());
    eocd_bomb.extend_from_slice(&0xFFFFu16.to_le_bytes());
    eocd_bomb.extend_from_slice(&0xFFFFu16.to_le_bytes());
    eocd_bomb.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    eocd_bomb.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    eocd_bomb.extend_from_slice(&0u16.to_le_bytes());
    assert!(
        DocxImporter.import(&eocd_bomb).is_err(),
        "1M-entry EOCD bomb must fail"
    );

    // 4F. Registry sniff rejections: `.docm`, legacy OLE2 `.doc` renamed `.docx`, `.odt`, `.xlsx`, `.pptx`.
    let mut registry = ImporterRegistry::new();
    registry.register(DocxImporter);
    registry = registry.with_builtin_text_importers();

    let ole2 = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1legacy doc payload";
    assert!(registry.sniff(Some("old.docx"), ole2).is_err());

    let valid_docx = DocxBuilder::new().build_with_body("<w:p><w:r><w:t>Hi</w:t></w:r></w:p>");
    let docm_err = match registry.sniff(Some("macro.docm"), &valid_docx) {
        Err(e) => e,
        Ok(_) => panic!("expected .docm rejection"),
    };
    assert!(
        docm_err.user_message.contains(".docx"),
        "got {}",
        docm_err.user_message
    );

    // Build synthetic ODT, XLSX, PPTX zips and confirm rejection.
    for (fname, entry_name, entry_body) in [
        (
            "book.odt",
            "mimetype",
            b"application/vnd.oasis.opendocument.text".as_slice(),
        ),
        ("sheet.xlsx", "xl/workbook.xml", b"<workbook/>".as_slice()),
        (
            "deck.pptx",
            "ppt/presentation.xml",
            b"<presentation/>".as_slice(),
        ),
    ] {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            zw.start_file(entry_name, SimpleFileOptions::default())
                .unwrap();
            zw.write_all(entry_body).unwrap();
            zw.finish().unwrap();
        }
        let zip_bytes = cursor.into_inner();
        assert!(!DocxImporter.can_import(fname, &zip_bytes));
        assert!(registry.sniff(Some(fname), &zip_bytes).is_err());
    }
}

#[test]
fn golden_5_quire_local_evidence_styles_depth_nesting_and_rank_fallback() {
    // 5A. Explicit direct `outlineLvl`: `[Part I [Ch 1, Ch 2], Part II [Ch 3], Appendix A]`
    // Appendix A has `QuireBackMatter` at depth 0, so it MUST sit at root depth 0 (NOT inside Part II!).
    let mut b = DocxBuilder::new();
    b.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="QuireFrontMatter"><w:name w:val="QuireFrontMatter"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuirePart"><w:name w:val="QuirePart"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireBackMatter"><w:name w:val="QuireBackMatter"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireHeading2"><w:name w:val="QuireHeading2"/></w:style>
        "#,
    );
    let body = r#"
    <w:p><w:pPr><w:pStyle w:val="QuireFrontMatter"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Prologue</w:t></w:r></w:p>
    <w:p><w:r><w:t>Before the dawn.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuirePart"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Part I</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireChapter"/><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Chapter 1</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireHeading2"/></w:pPr><w:r><w:t>Inner Heading</w:t></w:r></w:p>
    <w:p><w:r><w:t>Body 1.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireChapter"/><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Chapter 2</w:t></w:r></w:p>
    <w:p><w:r><w:t>Body 2.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuirePart"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Part II</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireChapter"/><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Chapter 3</w:t></w:r></w:p>
    <w:p><w:r><w:t>Body 3.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireBackMatter"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Appendix A</w:t></w:r></w:p>
    <w:p><w:r><w:t>Appendix text.</w:t></w:r></w:p>
    "#;
    let work = DocxImporter
        .import(&b.build_with_body(body))
        .expect("import Quire* docx");

    assert_eq!(
        work.tree.len(),
        4,
        "expected [FrontMatter, Part I, Part II, BackMatter] at root"
    );
    assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
    assert_eq!(work.tree[0].title, "Prologue");
    assert_eq!(work.tree[1].kind, NodeKind::Part);
    assert_eq!(work.tree[1].children.len(), 2);
    assert!(
        work.tree[1].children[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Heading { level: 2, .. }))
    );
    assert_eq!(work.tree[2].kind, NodeKind::Part);
    assert_eq!(work.tree[2].children.len(), 1);
    assert_eq!(work.tree[3].kind, NodeKind::BackMatter);
    assert_eq!(work.tree[3].title, "Appendix A");

    // 5B. Rank fallback when Word strips direct `w:outlineLvl` on Quire* styles:
    // RFC rank order: Book(0) > Volume(1) > Part(2) > leaf(3).
    let mut fb = DocxBuilder::new();
    fb.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="QuireBook"><w:name w:val="QuireBook"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireVolume"><w:name w:val="QuireVolume"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuirePart"><w:name w:val="QuirePart"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/></w:style>
        "#,
    );
    let fb_body = r#"
    <w:p><w:pPr><w:pStyle w:val="QuireBook"/></w:pPr><w:r><w:t>Book 1</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireVolume"/></w:pPr><w:r><w:t>Vol 1</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuirePart"/></w:pPr><w:r><w:t>Part 1</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireChapter"/></w:pPr><w:r><w:t>Ch 1</w:t></w:r></w:p>
    <w:p><w:r><w:t>Deep text.</w:t></w:r></w:p>
    "#;
    let fb_work = DocxImporter
        .import(&fb.build_with_body(fb_body))
        .expect("rank fallback docx");
    assert_eq!(fb_work.tree.len(), 1);
    assert_eq!(fb_work.tree[0].kind, NodeKind::Book);
    assert_eq!(fb_work.tree[0].children[0].kind, NodeKind::Volume);
    assert_eq!(fb_work.tree[0].children[0].children[0].kind, NodeKind::Part);
    assert_eq!(
        fb_work.tree[0].children[0].children[0].children[0].kind,
        NodeKind::Chapter
    );
}

#[test]
fn footnote_reference_memory_bomb_trips_budget() {
    // One ~128 KiB footnote referenced 600 times (~76 MiB expanded > 48 MiB MAX_IMPORT_TEXT_BYTES)
    // must fail loudly on ImportContentBudget pre-clone rather than allocating unbounded memory.
    let mut b = DocxBuilder::new();
    b.set_styles(standard_styles_xml());
    let big_note = "word ".repeat(26_000); // ~130 KiB, 26,000 words
    let footnotes_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>{big_note}</w:t></w:r></w:p></w:footnote>
</w:footnotes>"#
    );
    b.add_entry("word/footnotes.xml", footnotes_xml.into_bytes());
    b.add_doc_rel("rFn", TRANS_FOOTNOTES_REL, "footnotes.xml", false);

    let mut body = String::from("<w:p><w:r><w:t>Start</w:t></w:r>");
    for _ in 0..600 {
        body.push_str(r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#);
    }
    body.push_str("</w:p>");
    let bytes = b.build_with_body(&body);
    let err = DocxImporter
        .import(&bytes)
        .expect_err("repeated large footnote bomb must trip budget");
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("limit")
            || msg.contains("budget")
            || msg.contains("text")
            || msg.contains("word"),
        "expected budget limit error, got: {err}"
    );
}

#[test]
fn tracked_formatting_changes_accept_current_properties() {
    let mut b = DocxBuilder::new();
    b.set_styles(standard_styles_xml());
    let body = r#"
    <w:p>
      <w:pPr>
        <w:pStyle w:val="Heading1"/>
        <w:pPrChange w:id="1" w:author="Editor" w:date="2026-01-01T00:00:00Z">
          <w:pPr><w:pStyle w:val="Normal"/></w:pPr>
        </w:pPrChange>
      </w:pPr>
      <w:r><w:t>Chapter One</w:t></w:r>
    </w:p>
    <w:p>
      <w:r>
        <w:rPr>
          <w:b/>
          <w:rPrChange w:id="2" w:author="Editor" w:date="2026-01-01T00:00:00Z">
            <w:rPr><w:b w:val="0"/></w:rPr>
          </w:rPrChange>
        </w:rPr>
        <w:t>Accepted bold</w:t>
      </w:r>
    </w:p>
    <w:p>
      <w:pPr>
        <w:pStyle w:val="Heading1"/>
        <w:pPrChange w:id="3" w:author="Editor" w:date="2026-01-01T00:00:00Z">
          <w:pPr><w:pStyle w:val="Normal"/></w:pPr>
        </w:pPrChange>
      </w:pPr>
      <w:r><w:t>Chapter Two</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>Second body.</w:t></w:r></w:p>
    <w:sectPr>
      <w:sectPrChange w:id="4" w:author="Editor" w:date="2026-01-01T00:00:00Z">
        <w:sectPr><w:bidi/></w:sectPr>
      </w:sectPrChange>
    </w:sectPr>
    "#;
    let work = DocxImporter
        .import(&b.build_with_body(body))
        .expect("import docx with tracked formatting changes");
    assert_eq!(work.tree.len(), 2, "Heading1 chapters must split cleanly");
    assert_eq!(work.tree[0].title, "Chapter One");
    assert_eq!(work.tree[1].title, "Chapter Two");
    assert_eq!(
        work.source_page_direction, None,
        "old sectPrChange w:bidi must not flip current LTR document to RTL"
    );
    match &work.tree[0].blocks[0] {
        Block::Paragraph { content, .. } => {
            assert!(
                matches!(content.first(), Some(Inline::Strong(_))),
                "accepted w:b must not be overwritten by w:rPrChange w:b=0: {content:?}"
            );
        }
        other => panic!("expected paragraph, got {other:?}"),
    }
}

#[test]
fn quire_part_intro_prose_stays_inside_part() {
    let mut b = DocxBuilder::new();
    b.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="QuirePart"><w:name w:val="QuirePart"/></w:style>
        <w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/></w:style>
        "#,
    );
    let body = r#"
    <w:p><w:pPr><w:pStyle w:val="QuirePart"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Part I</w:t></w:r></w:p>
    <w:p><w:r><w:t>An epigraph introducing Part I.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="QuireChapter"/><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Chapter 1</w:t></w:r></w:p>
    <w:p><w:r><w:t>Chapter 1 body.</w:t></w:r></w:p>
    "#;
    let work = DocxImporter
        .import(&b.build_with_body(body))
        .expect("import QuirePart with intro prose");
    assert_eq!(
        work.tree.len(),
        1,
        "Part intro prose must NOT flush to root before Part I: {:?}",
        work.tree
    );
    assert_eq!(work.tree[0].kind, NodeKind::Part);
    assert_eq!(work.tree[0].title, "Part I");
    assert_eq!(work.tree[0].blocks.len(), 1);
    assert!(
        work.tree[0].blocks[0]
            .plain_text()
            .contains("An epigraph introducing Part I.")
    );
    assert_eq!(work.tree[0].children.len(), 1);
    assert_eq!(work.tree[0].children[0].kind, NodeKind::Chapter);
    assert_eq!(work.tree[0].children[0].title, "Chapter 1");
}

#[test]
fn table_cell_images_preserved_and_ragged_rows_not_padded() {
    let mut b = DocxBuilder::new();
    b.set_styles(standard_styles_xml());
    b.add_entry("word/media/cellpic.png", tiny_png());
    b.add_doc_rel("rCellImg", TRANS_IMAGE_REL, "media/cellpic.png", false);

    let mut wide_row = String::new();
    for i in 0..64 {
        wide_row.push_str(&format!(
            "<w:tc><w:p><w:r><w:t>h{i}</w:t></w:r></w:p></w:tc>"
        ));
    }
    let body = format!(
        r#"
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Tables</w:t></w:r></w:p>
    <w:tbl>
      <w:tr>{wide_row}</w:tr>
      <w:tr>
        <w:tc>
          <w:p><w:r><w:t>Cell text</w:t></w:r></w:p>
          <w:p><w:r><w:drawing><wp:inline><wp:docPr id="9" name="InCell" descr="Cell Photo"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rCellImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
        </w:tc>
      </w:tr>
    </w:tbl>
    "#
    );
    let work = DocxImporter
        .import(&b.build_with_body(&body))
        .expect("import table with cell image and ragged row");
    let blocks = &work.tree[0].blocks;
    assert_eq!(work.assets.len(), 1);
    assert_eq!(blocks.len(), 2, "expected Block::Table + Block::Image");
    match &blocks[0] {
        Block::Table { rows, .. } => {
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].len(), 64);
            assert_eq!(
                rows[1].len(),
                1,
                "short ragged row must not be padded to 64 empty cells in memory"
            );
        }
        other => panic!("expected table first, got {other:?}"),
    }
    match &blocks[1] {
        Block::Image { asset_id, alt, .. } => {
            assert_eq!(alt, "Cell Photo");
            assert!(
                work.assets.get(asset_id).is_some(),
                "table cell image asset must be referenced cleanly"
            );
        }
        other => panic!("expected image after table, got {other:?}"),
    }
}

#[test]
fn invisible_core_title_does_not_flip_h2_split_or_delete_differing_title() {
    // 1. Single leading H1 + >= 2 H2 chapters must split identically on H2 whether core.xml has
    //    dc:title or not!
    let body_h1_h2 = r#"
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Visible Book Title</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
    <w:p><w:r><w:t>First chapter body.</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
    <w:p><w:r><w:t>Second chapter body.</w:t></w:r></w:p>
    "#;
    let mut b_no_core = DocxBuilder::new();
    b_no_core.set_styles(standard_styles_xml());
    let work_no_core = DocxImporter
        .import(&b_no_core.build_with_body(body_h1_h2))
        .expect("import without core title");

    let mut b_with_core = DocxBuilder::new();
    b_with_core.set_core_props(Some("Hidden Metadata Title"), None, None);
    b_with_core.set_styles(standard_styles_xml());
    let work_with_core = DocxImporter
        .import(&b_with_core.build_with_body(body_h1_h2))
        .expect("import with differing core title");

    let mut b_matching_core = DocxBuilder::new();
    b_matching_core.set_core_props(Some("  visible book title  "), None, None);
    b_matching_core.set_styles(standard_styles_xml());
    let work_matching_core = DocxImporter
        .import(&b_matching_core.build_with_body(body_h1_h2))
        .expect("import with matching core title");

    // `core_title` alone must never flip heading-level splitting; all three split on H2.
    for work in [&work_no_core, &work_with_core, &work_matching_core] {
        assert!(
            work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportStructureSummary {
                    split_rule: ImportSplitRule::DocxH2Chapters,
                    ..
                })
            )),
            "expected DocxH2Chapters split rule, got {:?}",
            work.structured_import_warnings
        );
    }

    assert_eq!(work_no_core.tree.len(), 2);
    assert_eq!(work_no_core.metadata.title, "Visible Book Title");
    assert_eq!(work_matching_core.tree.len(), 2);
    assert_eq!(work_matching_core.tree[0].title, "Chapter One");
    assert_eq!(work_matching_core.tree[1].title, "Chapter Two");

    // When core.xml has a DIFFERENT title, the visible leading H1 must NOT be silently
    // deleted; it stays preserved as a visible front-matter heading ahead of the H2 chapters.
    assert_eq!(work_with_core.metadata.title, "Hidden Metadata Title");
    assert_eq!(work_with_core.tree.len(), 3);
    assert_eq!(work_with_core.tree[0].kind, NodeKind::FrontMatter);
    let fm_text: String = work_with_core.tree[0]
        .blocks
        .iter()
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        fm_text.contains("Visible Book Title"),
        "visible leading H1 must be preserved when core.xml title differs, got: {fm_text:?}"
    );
    assert_eq!(work_with_core.tree[1].title, "Chapter One");
    assert_eq!(work_with_core.tree[2].title, "Chapter Two");

    // 2. Leading Title-styled paragraph whose text differs from core.xml title must NOT be silently deleted.
    let mut b_diff_title = DocxBuilder::new();
    b_diff_title.set_core_props(Some("Draft Working File"), None, None);
    b_diff_title.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/></w:style>
        <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
        "#,
    );
    let diff_work = DocxImporter
        .import(&b_diff_title.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Dedication Banner</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body text.</w:t></w:r></w:p>
            "#,
        ))
        .expect("import differing Title paragraph");
    let all_text: String = diff_work
        .tree
        .iter()
        .flat_map(|n| n.blocks.iter())
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("Dedication Banner"),
        "differing Title paragraph must be preserved, not silently deleted: {all_text:?}"
    );
}

#[test]
fn unused_broken_or_bookmark_rels_do_not_abort_import() {
    let mut b = DocxBuilder::new();
    b.set_styles(standard_styles_xml());
    // Bookmark hyperlink without TargetMode="External" and unused broken relationship target.
    b.add_doc_rel("rBookmark", TRANS_HYPERLINK_REL, "#section1", false);
    b.add_doc_rel(
        "rUnusedBroken",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml",
        "../../../broken/unused.xml",
        false,
    );
    let bytes = b.build_with_body("<w:p><w:r><w:t>Valid manuscript prose.</w:t></w:r></w:p>");
    let work = DocxImporter
        .import(&bytes)
        .expect("unused or bookmark rels must not abort valid docx import");
    assert_eq!(work.tree.len(), 1);
    assert!(
        work.tree[0].blocks[0]
            .plain_text()
            .contains("Valid manuscript prose.")
    );
}

#[test]
fn ilvl_clamp_heading_footnotes_unterminated_fields_and_prefix_boundary() {
    // 1. ilvl="255" must not overflow u8 in debug or wrap to "%0".
    let mut b15 = DocxBuilder::new();
    b15.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="Heading1">
          <w:name w:val="heading 1"/>
          <w:pPr><w:outlineLvl w:val="0"/><w:numPr><w:ilvl w:val="255"/><w:numId w:val="1"/></w:numPr></w:pPr>
        </w:style>
        "#,
    );
    b15.set_numbering(
        r#"
        <w:abstractNum w:abstractNumId="1">
          <w:lvl w:ilvl="8"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val=""/></w:lvl>
        </w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
        "#,
    );
    let w15 = DocxImporter
        .import(&b15.build_with_body(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Deep</w:t></w:r></w:p>"#,
        ))
        .expect("ilvl=255 must clamp cleanly without overflow");
    assert_eq!(w15.tree[0].title, "1 Deep");

    // 2. Footnote inside Heading1 is excluded from chapter title and preserved in chapter body.
    let mut b16 = DocxBuilder::new();
    b16.set_styles(standard_styles_xml());
    b16.add_entry(
        "word/footnotes.xml",
        br#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>Source manuscript note.</w:t></w:r></w:p></w:footnote>
</w:footnotes>"#.to_vec(),
    );
    b16.add_doc_rel("rFn", TRANS_FOOTNOTES_REL, "footnotes.xml", false);
    let w16 = DocxImporter
        .import(&b16.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>
            <w:p><w:r><w:t>Opening sentence.</w:t></w:r></w:p>
            "#,
        ))
        .expect("import heading with footnote");
    assert_eq!(
        w16.tree[0].title, "Chapter One",
        "footnote text must not be embedded inside chapter title"
    );
    assert!(
        w16.tree[0].blocks.iter().any(|blk| matches!(
            blk,
            Block::Paragraph { content, .. }
                if content.iter().any(|i| matches!(i, Inline::Footnote(_)))
        )),
        "heading footnote must be preserved in chapter blocks: {:?}",
        w16.tree[0].blocks
    );

    // 3. Unterminated complex field (e.g. begin whose end was inside w:del) emits DocxFieldsOmitted.
    let mut b17 = DocxBuilder::new();
    b17.set_styles(standard_styles_xml());
    let w17 = DocxImporter
        .import(&b17.build_with_body(
            r#"
            <w:p><w:r><w:t>Visible opening.</w:t></w:r></w:p>
            <w:p>
              <w:r><w:fldChar w:fldCharType="begin"/></w:r>
              <w:r><w:instrText> HYPERLINK "https://example.com" </w:instrText></w:r>
              <w:del w:id="1"><w:r><w:fldChar w:fldCharType="end"/></w:r></w:del>
            </w:p>
            <w:p><w:r><w:t>Suppressed tail.</w:t></w:r></w:p>
            "#,
        ))
        .expect("import docx with unterminated field");
    assert!(
        w17.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::DocxFieldsOmitted { count }) if count >= 1
        )),
        "unterminated suppressing field must emit DocxFieldsOmitted: {:?}",
        w17.structured_import_warnings
    );

    // 4. Word/separator boundary on auto-numbering prefix so "1984" (prefix "1") and
    //    "I Am Legend" (prefix "I") keep their full text + auto-number prefix, while "I. Dawn"
    //    does not duplicate.
    let mut b18 = DocxBuilder::new();
    b18.set_styles(
        r#"
        <w:style w:type="paragraph" w:styleId="Heading1">
          <w:name w:val="heading 1"/>
          <w:pPr><w:outlineLvl w:val="0"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="RomanH1">
          <w:name w:val="RomanH1"/>
          <w:pPr><w:outlineLvl w:val="0"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr>
        </w:style>
        "#,
    );
    b18.set_numbering(
        r#"
        <w:abstractNum w:abstractNumId="1">
          <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/></w:lvl>
        </w:abstractNum>
        <w:abstractNum w:abstractNumId="2">
          <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1"/></w:lvl>
        </w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
        <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
        "#,
    );
    let w18 = DocxImporter
        .import(&b18.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>1984</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body 1.</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="RomanH1"/></w:pPr><w:r><w:t>I Am Legend</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body 2.</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="RomanH1"/></w:pPr><w:r><w:t>II. Already Prefixed</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body 3.</w:t></w:r></w:p>
            "#,
        ))
        .expect("import auto-numbered boundary headings");
    assert_eq!(w18.tree[0].title, "1 1984");
    assert_eq!(w18.tree[1].title, "I I Am Legend");
    assert_eq!(w18.tree[2].title, "II. Already Prefixed");
}

#[test]
fn one_mib_lvl_text_and_ten_thousand_list_paragraphs_stay_fast_and_capped() {
    let huge_lvl_text = format!("{}%1.", "A".repeat(1024 * 1024));
    let huge_style_name = "S".repeat(64 * 1024);
    let huge_lang = "en-US-".to_string() + &"x".repeat(4096);

    let mut b = DocxBuilder::new();
    b.set_styles(&format!(
        r#"
        <w:style w:type="paragraph" w:styleId="Heading1">
          <w:name w:val="heading 1"/>
          <w:pPr><w:outlineLvl w:val="0"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ListItem">
          <w:name w:val="{huge_style_name}"/>
          <w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>
          <w:rPr><w:lang w:val="{huge_lang}"/></w:rPr>
        </w:style>
        "#
    ));
    b.set_numbering(&format!(
        r#"
        <w:abstractNum w:abstractNumId="1">
          <w:lvl w:ilvl="0">
            <w:start w:val="1"/>
            <w:numFmt w:val="decimal"/>
            <w:lvlText w:val="{huge_lvl_text}"/>
          </w:lvl>
        </w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
        "#
    ));

    let mut body = String::with_capacity(10_000 * 80 + 256);
    body.push_str(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Start</w:t></w:r></w:p>"#,
    );
    for i in 0..10_000 {
        body.push_str(r#"<w:p><w:pPr><w:pStyle w:val="ListItem"/></w:pPr><w:r><w:t>Item "#);
        body.push_str(&i.to_string());
        body.push_str(r#"</w:t></w:r></w:p>"#);
    }
    let bytes = b.build_with_body(&body);

    let started = std::time::Instant::now();
    let work = DocxImporter
        .import(&bytes)
        .expect("1 MiB lvlText + 10,000 list items must import fast and cleanly");
    let elapsed = started.elapsed();

    assert!(
        elapsed.as_secs() < 10,
        "1 MiB lvlText + 10,000 list items took too long: {elapsed:?}"
    );
    assert_eq!(work.tree.len(), 1);
    assert!(
        work.tree[0].title.len() <= 300,
        "heading prefix from 1 MiB lvlText must be capped, got len={}",
        work.tree[0].title.len()
    );
    match &work.tree[0].blocks[0] {
        Block::List { ordered, items, .. } => {
            assert!(*ordered);
            assert_eq!(items.len(), 10_000);
        }
        other => panic!("expected ordered list of 10,000 items, got {other:?}"),
    }
}

#[test]
fn low_hardening_unresolved_notes_unterminated_drop_field_image_tables_and_bad_image_rel() {
    // 1. Unresolved footnote/endnote refs and unterminated Drop-kind TOC field emit warnings.
    let mut b_notes_field = DocxBuilder::new();
    b_notes_field.set_styles(standard_styles_xml());
    let work_nf = DocxImporter
        .import(&b_notes_field.build_with_body(
            r#"
            <w:p>
              <w:r><w:t>Body text</w:t></w:r>
              <w:r><w:footnoteReference w:id="99"/></w:r>
              <w:r><w:endnoteReference w:id="77"/></w:r>
            </w:p>
            <w:p>
              <w:r><w:fldChar w:fldCharType="begin"/></w:r>
              <w:r><w:instrText> TOC \o "1-3" </w:instrText></w:r>
              <w:r><w:fldChar w:fldCharType="separate"/></w:r>
              <w:r><w:t>Suppressed TOC entry without end</w:t></w:r>
            </w:p>
            "#,
        ))
        .expect("import with unresolved notes and unterminated TOC field");
    assert!(
        work_nf
            .import_warnings
            .iter()
            .any(|w| w.contains("unresolved footnote reference '99'")),
        "expected unresolved footnote warning: {:?}",
        work_nf.import_warnings
    );
    assert!(
        work_nf
            .import_warnings
            .iter()
            .any(|w| w.contains("unresolved endnote reference '77'")),
        "expected unresolved endnote warning: {:?}",
        work_nf.import_warnings
    );
    assert!(
        work_nf
            .import_warnings
            .iter()
            .any(|w| w.to_ascii_lowercase().contains("unterminated")),
        "expected unterminated field warning: {:?}",
        work_nf.import_warnings
    );

    // 2. Image-only table skips empty Block::Table, nested table collects images,
    //    and a single malformed image relationship warns and skips instead of aborting import.
    let mut b_img = DocxBuilder::new();
    b_img.set_styles(standard_styles_xml());
    b_img.add_entry("word/media/direct.png", tiny_png());
    b_img.add_entry("word/media/nested.png", tiny_png());
    b_img.add_doc_rel("rDirect", TRANS_IMAGE_REL, "media/direct.png", false);
    b_img.add_doc_rel("rNested", TRANS_IMAGE_REL, "media/nested.png", false);
    b_img.add_doc_rel(
        "rMalformed",
        TRANS_IMAGE_REL,
        "../../outside/secret.png",
        false,
    );

    let drawing = |rid: &str, descr: &str| {
        format!(
            r#"<w:r><w:drawing><wp:inline><wp:docPr id="1" name="P" descr="{descr}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="{rid}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )
    };
    let d_direct = drawing("rDirect", "Direct Plate");
    let d_nested = drawing("rNested", "Nested Plate");
    let d_bad = drawing("rMalformed", "Bad Plate");

    let work_img = DocxImporter
        .import(&b_img.build_with_body(&format!(
            r#"
            <w:p><w:r><w:t>Before layout table.</w:t></w:r></w:p>
            <w:p>{d_bad}</w:p>
            <w:tbl>
              <w:tr>
                <w:tc><w:p>{d_direct}</w:p></w:tc>
                <w:tc>
                  <w:tbl><w:tr><w:tc><w:p>{d_nested}</w:p></w:tc></w:tr></w:tbl>
                </w:tc>
              </w:tr>
            </w:tbl>
            "#
        )))
        .expect("malformed single image rel must warn and skip instead of aborting");

    let blocks = &work_img.tree[0].blocks;
    assert!(
        !blocks.iter().any(|b| matches!(b, Block::Table { .. })),
        "image-only table must not emit an empty Block::Table: {blocks:?}"
    );
    let image_alts: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Image { alt, .. } => Some(alt.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        image_alts,
        vec!["Direct Plate", "Nested Plate"],
        "both direct and nested table images must be extracted cleanly"
    );
    assert!(
        work_img
            .structured_import_warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::ImportMissingImage { .. }))),
        "malformed image target must emit ImportMissingImage warning: {:?}",
        work_img.structured_import_warnings
    );
}

#[test]
fn docx_export_round_trips_rich_corpus_hierarchy_styles_svg_and_webp() {
    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::diagnostics::WarningDetail;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat, ExportScope};
    use quire_core::model::{
        AssetStore, Block, ImagePlacement, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind,
        Project, TextAlign, Work, WorkMetadata,
    };
    use quire_core::session::QuireSession;

    let make_png = |w: u32, h: u32, rgb: [u8; 3]| -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for p in img.pixels_mut() {
            *p = image::Rgb(rgb);
        }
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    let make_webp = |w: u32, h: u32, rgb: [u8; 3]| -> Vec<u8> {
        let mut img = image::RgbImage::new(w, h);
        for p in img.pixels_mut() {
            *p = image::Rgb(rgb);
        }
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::WebP)
            .unwrap();
        out.into_inner()
    };
    let svg_bytes = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80"><circle cx="60" cy="40" r="30" fill="#115588"/></svg>"##.to_vec();
    let png_bytes = make_png(24, 16, [30, 60, 90]);
    let webp_bytes = make_webp(20, 14, [15, 100, 180]);
    let hidden_bytes = make_png(10, 10, [200, 30, 30]);

    let mut assets = AssetStore::default();
    let png_id = assets.insert("plate.png", "image/png", png_bytes.clone());
    let webp_id = assets.insert("sketch.webp", "image/webp", webp_bytes.clone());
    let svg_id = assets.insert("emblem.svg", "image/svg+xml", svg_bytes.clone());
    let hidden_id = assets.insert("hidden.png", "image/png", hidden_bytes);

    let work = Work {
        metadata: WorkMetadata {
            title: "Wave 4E DOCX Proof Book".into(),
            authors: vec!["Mary Shelley".into()],
            language: Some("en-US".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Preface".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Front matter opening.".into())]),
                    // Depth-0 chapter subheadings level 2..=6
                    Block::Heading {
                        level: 2,
                        content: vec![Inline::Text("Sub Two".into())],
                        align: Some(TextAlign::Center),
                    },
                    Block::Heading {
                        level: 6,
                        content: vec![Inline::Text("Sub Six".into())],
                        align: None,
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Book,
                title: "Book One".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Volume,
                    title: "Volume I".into(),
                    blocks: Vec::new(),
                    children: vec![LiteraryNode {
                        id: NodeId(4),
                        kind: NodeKind::Part,
                        title: "Part I".into(),
                        blocks: Vec::new(),
                        children: vec![
                            LiteraryNode {
                                id: NodeId(5),
                                kind: NodeKind::Chapter,
                                title: "Deep Chapter".into(),
                                blocks: vec![
                                    // Depth-3 subheadings level 2..=6 (tests Heading5/6 + QuireHeading4..6)
                                    Block::Heading {
                                        level: 2,
                                        content: vec![Inline::Text("Deep H2".into())],
                                        align: None,
                                    },
                                    Block::Heading {
                                        level: 3,
                                        content: vec![Inline::Text("Deep H3".into())],
                                        align: Some(TextAlign::Right),
                                    },
                                    Block::Heading {
                                        level: 4,
                                        content: vec![Inline::Text("Deep H4".into())],
                                        align: None,
                                    },
                                    Block::Heading {
                                        level: 5,
                                        content: vec![Inline::Text("Deep H5".into())],
                                        align: None,
                                    },
                                    Block::Heading {
                                        level: 6,
                                        content: vec![Inline::Text("Deep H6".into())],
                                        align: Some(TextAlign::Center),
                                    },
                                    // All 8 inlines including ruby inside footnote
                                    Block::paragraph(vec![
                                        Inline::Text("Run ".into()),
                                        Inline::Emphasis(vec![Inline::Text("em".into())]),
                                        Inline::Text(" ".into()),
                                        Inline::Strong(vec![Inline::Text("strong".into())]),
                                        Inline::Text(" X".into()),
                                        Inline::Subscript("1".into()),
                                        Inline::Superscript("2".into()),
                                        Inline::LineBreak,
                                        Inline::Ruby {
                                            base: "東京".into(),
                                            annotation: "とうきょう".into(),
                                        },
                                        Inline::Footnote(vec![
                                            Inline::Text("Note with ".into()),
                                            Inline::Ruby {
                                                base: "京都".into(),
                                                annotation: "きょうと".into(),
                                            },
                                        ]),
                                    ]),
                                    // Literal "***" paragraph + real SceneBreak
                                    Block::paragraph(vec![Inline::Text("***".into())]),
                                    Block::SceneBreak,
                                    // Literal "• item" list item + ordered list
                                    Block::list(
                                        false,
                                        vec![
                                            vec![Inline::Text("• item literal".into())],
                                            vec![Inline::Text("Plain item".into())],
                                        ],
                                    ),
                                    Block::list(
                                        true,
                                        vec![
                                            vec![Inline::Text("Alpha".into())],
                                            vec![Inline::Text("Beta".into())],
                                        ],
                                    ),
                                    Block::BlockQuote(vec![Block::aligned_paragraph(
                                        vec![Inline::Text("Block quote line.".into())],
                                        Some(TextAlign::Right),
                                    )]),
                                    Block::Table {
                                        headers: Vec::new(),
                                        rows: vec![vec![
                                            vec![Inline::Text("NoHdr1".into())],
                                            vec![Inline::Text("NoHdr2".into())],
                                        ]],
                                    },
                                    Block::Table {
                                        headers: vec![
                                            vec![Inline::Text("Key".into())],
                                            vec![Inline::Text("Val".into())],
                                        ],
                                        rows: vec![vec![
                                            vec![Inline::Text("K1".into())],
                                            vec![Inline::Text("V1".into())],
                                        ]],
                                    },
                                ],
                                children: Vec::new(),
                            },
                            LiteraryNode {
                                id: NodeId(6),
                                kind: NodeKind::Chapter,
                                title: "Poetry & Media".into(),
                                blocks: vec![
                                    // >50% left-aligned poetry chapter must survive dominant-align suppression
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Stanza line 1".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Stanza line 2".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Stanza line 3".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Stanza line 4".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Stanza line 5".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::Image {
                                        asset_id: png_id.clone(),
                                        alt: "PNG Plate".into(),
                                        caption: Some("Initial".into()),
                                    },
                                    Block::Image {
                                        asset_id: webp_id.clone(),
                                        alt: "WebP Sketch".into(),
                                        caption: Some("Transcoded WebP".into()),
                                    },
                                    Block::Image {
                                        asset_id: svg_id.clone(),
                                        alt: "Vector Emblem".into(),
                                        caption: Some("SVG caption".into()),
                                    },
                                    Block::Image {
                                        asset_id: hidden_id.clone(),
                                        alt: "Hidden Image".into(),
                                        caption: None,
                                    },
                                ],
                                children: Vec::new(),
                            },
                        ],
                    }],
                }],
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Part,
                title: "Part II".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(8),
                    kind: NodeKind::Chapter,
                    title: "Depth One Chapter".into(),
                    blocks: vec![
                        Block::Heading {
                            level: 2,
                            content: vec![Inline::Text("Part-depth H2".into())],
                            align: None,
                        },
                        Block::Heading {
                            level: 6,
                            content: vec![Inline::Text("Part-depth H6".into())],
                            align: None,
                        },
                        Block::paragraph(vec![Inline::Text("Part II prose.".into())]),
                    ],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(9),
                kind: NodeKind::BackMatter,
                title: "Appendix A".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Trailing root appendix.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets,
        source_format: None,
        source_page_direction: None,
        source_writing_mode: None,
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: None,
        replaced_asset_ids: Default::default(),
        replaced_asset_source_hashes: Default::default(),
        structure_decision: None,
    };

    let mut project = Project::from_work(work.clone());
    project.image_overrides.insert(
        png_id.clone(),
        ImageSpec {
            caption_override: Some("Overridden DOCX caption".into()),
            ..ImageSpec::default()
        },
    );
    project.image_overrides.insert(
        hidden_id.clone(),
        ImageSpec {
            placement: ImagePlacement::Hidden,
            ..ImageSpec::default()
        },
    );

    let mut session = QuireSession::new();
    let seed = quire_core::archive::export_project_archive(&project).expect("seed archive");
    session.load_project_archive(&seed).expect("load archive");
    let out = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::Docx,
        )))
        .expect("export docx");
    let CoreOutput::ManuscriptExported {
        format,
        bytes,
        filename_ext,
        mime_type,
        hidden_images_omitted,
        structured_warnings,
        ..
    } = out
    else {
        panic!("expected ManuscriptExported");
    };
    assert_eq!(format, ExportManuscriptFormat::Docx);
    assert_eq!(filename_ext, "docx");
    assert_eq!(
        mime_type,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    );
    assert_eq!(hidden_images_omitted, 1);
    assert!(structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ExportHiddenImagesOmitted { count: 1 })
    )));
    assert!(structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ExportWebpTranscodedToPng { count: 1 })
    )));
    assert!(structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxExportSvgCompatibility { count: 1 })
    )));

    let reimported = DocxImporter.import(&bytes).expect("reimport docx");
    assert_eq!(reimported.metadata.title, work.metadata.title);
    assert_eq!(reimported.metadata.authors, work.metadata.authors);

    let mut expected = work.clone();
    let media_blocks = &mut expected.tree[1].children[0].children[0].children[1].blocks;
    if let Block::Image { caption, .. } = &mut media_blocks[5] {
        *caption = Some("Overridden DOCX caption".into());
    }
    media_blocks.remove(8); // hidden image omitted

    quire_core::testkit::book_diff::assert_same_book(&expected, &reimported);

    // Verify ExportScope::Volume filters DOCX export to only the selected volume.
    session
        .set_physical_splits(vec![
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(5)],
                include_toc: None,
                toc: None,
            },
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(6), NodeId(8), NodeId(9)],
                include_toc: None,
                toc: None,
            },
        ])
        .expect("split into 2 volumes");
    let mut vol_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    vol_args.scope = ExportScope::Volume;
    vol_args.volume_id = Some(2);
    let CoreOutput::ManuscriptExported {
        bytes: vol2_bytes, ..
    } = session
        .execute(CoreCommand::ExportManuscript(vol_args))
        .expect("export vol 2 docx")
    else {
        panic!("expected ManuscriptExported");
    };
    let vol2_work = DocxImporter
        .import(&vol2_bytes)
        .expect("reimport vol 2 docx");
    assert_eq!(vol2_work.reading_order_nodes().len(), 3);
}

#[test]
fn docx_multi_author_emits_single_dc_creator_and_roundtrips() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{LiteraryNode, NodeId, Project, Work};
    use std::io::Read;

    let mut work = Work::default();
    work.metadata.title = "Shared Chronicle".into();
    work.metadata.authors = vec!["Ada Lovelace".into(), "   ".into(), "Grace Hopper".into()];
    let ch = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Chapter One".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Joint opening paragraph.".into(),
        )])],
        children: Vec::new(),
    };
    work.tree.push(ch);
    work.next_node_id = Some(2);

    let project = Project::from_work(work);
    let args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    let exported = export_docx(&project, &args).expect("export docx");

    let mut zr = zip::ZipArchive::new(Cursor::new(&exported.bytes)).expect("open docx zip");
    let mut core_xml = String::new();
    zr.by_name("docProps/core.xml")
        .expect("docProps/core.xml")
        .read_to_string(&mut core_xml)
        .expect("read core.xml");
    assert_eq!(
        core_xml.matches("<dc:creator>").count(),
        1,
        "OPC coreProperties must emit at most one <dc:creator>: {core_xml}"
    );
    assert!(
        core_xml.contains("<dc:creator>Ada Lovelace; Grace Hopper</dc:creator>"),
        "expected joined creators in core.xml: {core_xml}"
    );

    let reimported = DocxImporter
        .import(&exported.bytes)
        .expect("reimport multi-author docx");
    assert_eq!(
        reimported.metadata.authors,
        vec!["Ada Lovelace".to_string(), "Grace Hopper".to_string()]
    );
}

#[test]
fn docx_export_preserves_container_own_prose_and_roundtrips() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{LiteraryNode, NodeId, Project, Work};

    let mut work = Work::default();
    work.metadata.title = "Part Epigraph Book".into();
    let ch = LiteraryNode {
        id: NodeId(2),
        kind: NodeKind::Chapter,
        title: "Chapter One".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Chapter one prose.".into(),
        )])],
        children: Vec::new(),
    };
    let part = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Part,
        title: "Part I".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "An opening epigraph for Part I.".into(),
        )])],
        children: vec![ch],
    };
    work.tree.push(part);
    work.next_node_id = Some(3);

    let project = Project::from_work(work);
    let args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    let exported = export_docx(&project, &args).expect("export docx");

    // Verify `word/document.xml` emits container prose right after `QuirePart` and before `Chapter One`.
    let mut zr = zip::ZipArchive::new(Cursor::new(&exported.bytes)).expect("open docx");
    let mut doc_xml = String::new();
    std::io::Read::read_to_string(
        &mut zr.by_name("word/document.xml").expect("word/document.xml"),
        &mut doc_xml,
    )
    .expect("read document.xml");
    let part_pos = doc_xml.find("Part I").expect("Part I heading");
    let epigraph_pos = doc_xml
        .find("An opening epigraph for Part I.")
        .expect("Part I epigraph");
    let ch_pos = doc_xml.find("Chapter One").expect("Chapter One heading");
    assert!(
        part_pos < epigraph_pos && epigraph_pos < ch_pos,
        "container prose must appear between container heading and child chapter in document.xml"
    );

    let reimported = DocxImporter
        .import(&exported.bytes)
        .expect("reimport docx with container epigraph");
    assert_eq!(reimported.tree.len(), 1);
    assert_eq!(reimported.tree[0].kind, NodeKind::Part);
    assert_eq!(reimported.tree[0].title, "Part I");
    // DocxImporter attaches Part intro prose directly onto Part I's own blocks, matching EPUB and Markdown.
    assert_eq!(reimported.tree[0].blocks.len(), 1);
    assert_eq!(
        reimported.tree[0].blocks[0],
        Block::paragraph(vec![Inline::Text("An opening epigraph for Part I.".into())])
    );
    assert_eq!(reimported.tree[0].children.len(), 1);
    assert_eq!(reimported.tree[0].children[0].title, "Chapter One");
}

#[test]
fn docx_import_falls_back_to_raster_blip_when_svg_blip_broken_or_missing() {
    let png = tiny_png();
    let mut builder = DocxBuilder::new();
    builder.set_styles(standard_styles_xml());
    builder.add_entry("word/media/fallback.png", png.clone());
    builder.add_entry("word/media/broken.svg", b"<svg><unclosed".to_vec());
    builder.add_doc_rel("rPng", TRANS_IMAGE_REL, "media/fallback.png", false);
    builder.add_doc_rel("rBrokenSvg", TRANS_IMAGE_REL, "media/broken.svg", false);
    builder.add_doc_rel(
        "rExtSvg",
        TRANS_IMAGE_REL,
        "https://example.com/external.svg",
        true,
    );

    let body = r#"
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Gallery</w:t></w:r>
    </w:p>
    <w:p>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:docPr id="1" name="BrokenSvg" descr="Fallback A"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
                <pic:pic>
                  <pic:blipFill>
                    <a:blip r:embed="rPng">
                      <a:extLst>
                        <a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">
                          <asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rBrokenSvg"/>
                        </a:ext>
                      </a:extLst>
                    </a:blip>
                  </pic:blipFill>
                </pic:pic>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
    <w:p>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:docPr id="2" name="MissingSvg" descr="Fallback B"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
                <pic:pic>
                  <pic:blipFill>
                    <a:blip r:embed="rPng">
                      <a:extLst>
                        <a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">
                          <asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rMissingSvg"/>
                        </a:ext>
                      </a:extLst>
                    </a:blip>
                  </pic:blipFill>
                </pic:pic>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
    <w:p>
      <w:r>
        <w:drawing>
          <wp:inline>
            <wp:docPr id="3" name="ExternalSvg" descr="Fallback C"/>
            <a:graphic>
              <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
                <pic:pic>
                  <pic:blipFill>
                    <a:blip r:embed="rPng">
                      <a:extLst>
                        <a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">
                          <asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rExtSvg"/>
                        </a:ext>
                      </a:extLst>
                    </a:blip>
                  </pic:blipFill>
                </pic:pic>
              </a:graphicData>
            </a:graphic>
          </wp:inline>
        </w:drawing>
      </w:r>
    </w:p>
    "#;

    let bytes = builder.build_with_body(body);
    let work = DocxImporter
        .import(&bytes)
        .expect("import docx with svgBlip fallback");
    assert_eq!(work.tree.len(), 1);
    let images: Vec<_> = work.tree[0]
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Image { asset_id, alt, .. } => Some((asset_id, alt.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        images.len(),
        3,
        "all three drawings must fall back to the valid PNG raster"
    );
    assert_eq!(images[0].1, "Fallback A");
    assert_eq!(images[1].1, "Fallback B");
    assert_eq!(images[2].1, "Fallback C");
    for (asset_id, _) in images {
        let asset = work.assets.get(asset_id).expect("asset present");
        assert_eq!(asset.mime, "image/png");
        assert_eq!(asset.bytes, png);
    }
}

#[test]
fn docx_import_direct_jc_overrides_quire_align_style() {
    let mut builder = DocxBuilder::new();
    builder.set_styles(&format!(
        "{}\n{}",
        standard_styles_xml(),
        r#"
        <w:style w:type="paragraph" w:styleId="QuireAlignCenter">
          <w:name w:val="Quire Align Center"/>
          <w:basedOn w:val="Normal"/>
          <w:pPr><w:jc w:val="center"/></w:pPr>
        </w:style>
        "#
    ));
    let body = r#"
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Alignments</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="QuireAlignCenter"/></w:pPr>
      <w:r><w:t>Still centered</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="QuireAlignCenter"/><w:jc w:val="right"/></w:pPr>
      <w:r><w:t>Overridden right</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="QuireAlignCenter"/><w:jc w:val="both"/></w:pPr>
      <w:r><w:t>Overridden justified</w:t></w:r>
    </w:p>
    "#;
    let bytes = builder.build_with_body(body);
    let work = DocxImporter.import(&bytes).expect("import docx");
    assert_eq!(work.tree.len(), 1);
    assert_eq!(work.tree[0].blocks.len(), 3);
    assert_eq!(
        work.tree[0].blocks[0],
        Block::Paragraph {
            content: vec![Inline::Text("Still centered".into())],
            align: Some(TextAlign::Center),
        }
    );
    assert_eq!(
        work.tree[0].blocks[1],
        Block::Paragraph {
            content: vec![Inline::Text("Overridden right".into())],
            align: Some(TextAlign::Right),
        }
    );
    assert_eq!(
        work.tree[0].blocks[2],
        Block::Paragraph {
            content: vec![Inline::Text("Overridden justified".into())],
            align: None,
        }
    );
}

/// Imports a chapter of four paragraphs that get `inherited` from `level` of their style chain, and
/// returns their alignments. The first `aligned` of them also carry `direct` themselves.
fn import_four_paragraphs(
    rtl: bool,
    level: &str,
    inherited: Option<&str>,
    direct: &str,
    aligned: usize,
) -> Vec<Option<TextAlign>> {
    let set_at = |wanted: &str| match inherited {
        Some(jc) if level == wanted => format!("<w:pPr><w:jc w:val=\"{jc}\"/></w:pPr>"),
        _ => String::new(),
    };
    let mut builder = DocxBuilder::new();
    builder.set_styles(&format!(
        r#"
        <w:docDefaults><w:pPrDefault>{}</w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/>{}</w:style>
        <w:style w:type="paragraph" w:styleId="BodyText">
          <w:name w:val="Body Text"/><w:basedOn w:val="Normal"/>{}
        </w:style>
        "#,
        set_at("docDefaults"),
        set_at("Normal"),
        set_at("BodyText"),
    ));
    let bidi = if rtl { "<w:bidi/>" } else { "" };
    let body: String = (0..4)
        .map(|n| {
            let jc = if n < aligned {
                format!("<w:jc w:val=\"{direct}\"/>")
            } else {
                String::new()
            };
            format!(
                "<w:p><w:pPr><w:pStyle w:val=\"BodyText\"/>{bidi}{jc}</w:pPr>\
                 <w:r><w:t>Paragraph {n}.</w:t></w:r></w:p>"
            )
        })
        .collect();
    let work = DocxImporter
        .import(&builder.build_with_body(&body))
        .expect("import aligned paragraphs");
    assert_eq!(work.tree.len(), 1);
    work.tree[0]
        .blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph { align, .. } => *align,
            other => panic!("expected a paragraph: {other:?}"),
        })
        .collect()
}

/// The edge where lines start, the two ways to ask for it, and the far edge in OOXML.
const READING_EDGES: [(bool, TextAlign, [&str; 2], &str); 2] = [
    (false, TextAlign::Left, ["left", "start"], "right"),
    (true, TextAlign::Right, ["right", "start"], "left"),
];

#[test]
fn docx_alignment_set_against_the_style_stays_on_every_paragraph_that_has_it() {
    for (rtl, edge, names, far) in READING_EDGES {
        let far_edge = if rtl {
            TextAlign::Left
        } else {
            TextAlign::Right
        };
        for (inherited, kept) in [
            ("both", None),
            ("center", Some(TextAlign::Center)),
            (far, Some(far_edge)),
        ] {
            for level in ["docDefaults", "Normal", "BodyText"] {
                for direct in names {
                    for aligned in 0..=4 {
                        let expected: Vec<Option<TextAlign>> = (0..4)
                            .map(|n| if n < aligned { Some(edge) } else { kept })
                            .collect();
                        assert_eq!(
                            import_four_paragraphs(rtl, level, Some(inherited), direct, aligned),
                            expected,
                            "{aligned} of 4 set {direct} over {inherited} from {level}, rtl {rtl}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn docx_start_edge_restated_across_a_document_is_its_default_alignment() {
    for (rtl, edge, names, _) in READING_EDGES {
        for direct in names {
            // The styles say nothing: the edge is the default where most paragraphs ask for it.
            for aligned in 0..=4 {
                let expected: Vec<Option<TextAlign>> = (0..4)
                    .map(|n| (aligned <= 2 && n < aligned).then_some(edge))
                    .collect();
                assert_eq!(
                    import_four_paragraphs(rtl, "Normal", None, direct, aligned),
                    expected,
                    "{aligned} of 4 set {direct}, rtl {rtl}"
                );
            }
            // The styles already say so.
            for inherited in names {
                for level in ["docDefaults", "Normal", "BodyText"] {
                    for aligned in 0..=4 {
                        assert_eq!(
                            import_four_paragraphs(rtl, level, Some(inherited), direct, aligned),
                            [None; 4],
                            "{aligned} of 4 set {direct} over {inherited} from {level}, rtl {rtl}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn docx_alignment_overrides_stay_on_their_own_paragraphs_in_any_structure() {
    use quire_core::model::LiteraryNode;
    use quire_core::testkit::run_seeded;

    // Body text is justified. `Flush` paragraphs are left by their style, which is most of every
    // book below, so their alignment is its default. The `Kept` ones are left against the style.
    const STYLES: &str = r#"
        <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
          <w:name w:val="Normal"/><w:pPr><w:jc w:val="both"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Flush">
          <w:name w:val="Flush"/><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="left"/></w:pPr>
        </w:style>"#;
    const FLUSH: &str =
        r#"<w:p><w:pPr><w:pStyle w:val="Flush"/></w:pPr><w:r><w:t>Flush.</w:t></w:r></w:p>"#;
    const KEPT: &str =
        r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Kept.</w:t></w:r></w:p>"#;
    const OTHERS: [&str; 7] = [
        r#"<w:p><w:r><w:t>Justified.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Quote"/><w:jc w:val="left"/></w:pPr><w:r><w:t>Quoted.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Item.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>* * *</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Heading3"/><w:jc w:val="left"/></w:pPr><w:r><w:t>Subheading</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="SourceCode"/></w:pPr><w:r><w:t>code</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>Cell.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    ];

    fn check_paragraphs(nodes: &[LiteraryNode], kept: &mut usize) {
        for node in nodes {
            for block in &node.blocks {
                let Block::Paragraph { content, align } = block else {
                    continue;
                };
                let words = collect_plain(content);
                let expected = (words == "Kept.").then_some(TextAlign::Left);
                assert_eq!(*align, expected, "{words}");
                *kept += usize::from(words == "Kept.");
            }
            check_paragraphs(&node.children, kept);
        }
    }

    run_seeded("docx_alignment_overrides", 96, |_seed, rng| {
        let (part, chapter) = *rng.choose(&[
            ("Heading1", "Heading2"),
            ("QuirePart", "QuireChapter"),
            ("Heading1", "Heading1"),
        ]);
        let mut blocks = Vec::new();
        let mut expected = 0usize;
        for _ in 0..rng.range(24) {
            if rng.bool_pct(40) {
                blocks.push(KEPT.to_string());
                expected += 1;
            } else {
                blocks.push(rng.choose(&OTHERS).to_string());
            }
        }
        blocks.extend(std::iter::repeat_n(FLUSH.to_string(), blocks.len() + 1));
        for style in [part, chapter] {
            for _ in 0..rng.range(4) {
                blocks.push(format!(
                    "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>"
                ));
            }
        }
        rng.shuffle(&mut blocks);

        let mut builder = DocxBuilder::new();
        builder.set_styles(STYLES);
        let work = DocxImporter
            .import(&builder.build_with_body(&blocks.concat()))
            .expect("import mixed structure");
        let mut kept = 0usize;
        check_paragraphs(&work.tree, &mut kept);
        assert_eq!(kept, expected, "{:?}", work.tree);
    });
}

#[test]
fn docx_deep_tree_quire_heading2_and_3_roundtrip_cleanly() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata};

    // 5 nested containers + leaf chapter forces level 2..=6 headings onto QuireHeading2..6.
    let leaf = LiteraryNode {
        id: NodeId(6),
        kind: NodeKind::Chapter,
        title: "Deep Chapter".into(),
        blocks: vec![
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("Deep H2".into())],
                align: None,
            },
            Block::Heading {
                level: 3,
                content: vec![Inline::Text("Deep H3".into())],
                align: None,
            },
            Block::Heading {
                level: 4,
                content: vec![Inline::Text("Deep H4".into())],
                align: None,
            },
            Block::paragraph(vec![Inline::Text("Deep body text.".into())]),
        ],
        children: Vec::new(),
    };
    let mut node = leaf;
    for id in (1u32..=5).rev() {
        node = LiteraryNode {
            id: NodeId(id),
            kind: match id {
                1 => NodeKind::Book,
                2 => NodeKind::Volume,
                _ => NodeKind::Part,
            },
            title: format!("Tier {id}"),
            blocks: Vec::new(),
            children: vec![node],
        };
    }
    let work = Work {
        metadata: WorkMetadata {
            title: "Deep Headings Roundtrip".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![node],
        ..Default::default()
    };

    let exported = export_docx(
        &Project::from_work(work),
        &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
    )
    .expect("export deep docx");
    let reimported = DocxImporter
        .import(&exported.bytes)
        .expect("reimport deep docx");

    let mut cur = &reimported.tree[0];
    for _ in 0..5 {
        assert_eq!(cur.children.len(), 1);
        cur = &cur.children[0];
    }
    assert_eq!(cur.kind, NodeKind::Chapter);
    assert_eq!(cur.title, "Deep Chapter");
    assert_eq!(
        cur.blocks[0],
        Block::Heading {
            level: 2,
            content: vec![Inline::Text("Deep H2".into())],
            align: None,
        }
    );
    assert_eq!(
        cur.blocks[1],
        Block::Heading {
            level: 3,
            content: vec![Inline::Text("Deep H3".into())],
            align: None,
        }
    );
    assert_eq!(
        cur.blocks[2],
        Block::Heading {
            level: 4,
            content: vec![Inline::Text("Deep H4".into())],
            align: None,
        }
    );
}

#[test]
fn docx_altcontent_text_deleted_paragraph_mark_and_corrupt_png_warning() {
    // 1. mc:AlternateContent whose mc:Choice carries text runs must skip mc:Fallback.
    let mut b_alt = DocxBuilder::new();
    b_alt.set_styles(standard_styles_xml());
    let work_alt = DocxImporter
        .import(&b_alt.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Alt</w:t></w:r></w:p>
            <w:p>
              <w:r><w:t xml:space="preserve">Before </w:t></w:r>
              <mc:AlternateContent>
                <mc:Choice Requires="w14"><w:r><w:t xml:space="preserve">CHOICETEXT </w:t></w:r></mc:Choice>
                <mc:Fallback><w:r><w:t xml:space="preserve">FALLBACKTEXT </w:t></w:r></mc:Fallback>
              </mc:AlternateContent>
              <w:r><w:t>after.</w:t></w:r>
            </w:p>
            <w:p>
              <mc:AlternateContent>
                <mc:Choice Requires="wps"><w:r><w:t>UNKNOWNNSCHOICE</w:t></w:r></mc:Choice>
                <mc:Fallback><w:r><w:t>FALLBACK2</w:t></w:r></mc:Fallback>
              </mc:AlternateContent>
            </w:p>
            "#,
        ))
        .expect("import altcontent docx");
    let alt_texts: Vec<String> = work_alt.tree[0]
        .blocks
        .iter()
        .map(Block::plain_text)
        .collect();
    assert_eq!(
        alt_texts,
        vec!["Before CHOICETEXT after.", "UNKNOWNNSCHOICE"]
    );

    // 2. Tracked deletion of a paragraph mark (<w:pPr><w:rPr><w:del/>) merges the
    //    following plain paragraph cleanly and counts toward DocxTrackChangesResolved.
    let mut b_del = DocxBuilder::new();
    b_del.set_styles(standard_styles_xml());
    let work_del = DocxImporter
        .import(&b_del.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Tracked</w:t></w:r></w:p>
            <w:p>
              <w:pPr><w:rPr><w:del w:id="7" w:author="A"/></w:rPr></w:pPr>
              <w:r><w:t xml:space="preserve">Para A with deleted mark, </w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>joined Para B.</w:t></w:r></w:p>
            "#,
        ))
        .expect("import tracked deleted para mark docx");
    let del_texts: Vec<String> = work_del.tree[0]
        .blocks
        .iter()
        .map(Block::plain_text)
        .collect();
    assert_eq!(del_texts, vec!["Para A with deleted mark, joined Para B."]);
    assert!(work_del.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::DocxTrackChangesResolved { deletions, .. }) if deletions >= 1
    )));

    // 3. Corrupt PNG must emit an unreadable/corrupt image warning, never
    //    "unsupported format (PNG) ... convert to PNG".
    let mut b_png = DocxBuilder::new();
    b_png.set_styles(standard_styles_xml());
    b_png.add_entry("word/media/broken.png", b"not-a-valid-png-payload".to_vec());
    b_png.add_doc_rel("rIdBadPng", TRANS_IMAGE_REL, "media/broken.png", false);
    let work_png = DocxImporter
        .import(&b_png.build_with_body(
            r#"
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Broken PNG</w:t></w:r></w:p>
            <w:p><w:r><w:t>Caption prose.</w:t></w:r></w:p>
            <w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Bad"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdBadPng"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
            "#,
        ))
        .expect("import corrupt png docx");
    assert!(
        !work_png
            .import_warnings
            .iter()
            .any(|w| w.contains("unsupported format") && w.contains("PNG")),
        "corrupt PNG must not claim PNG is an unsupported format: {:?}",
        work_png.import_warnings
    );
    assert!(
        work_png
            .import_warnings
            .iter()
            .any(|w| w.contains("corrupt or unreadable image") && w.contains("broken.png")),
        "expected corrupt/unreadable image warning, got: {:?}",
        work_png.import_warnings
    );
}

#[test]
fn docx_roundtrip_preserves_vertical_rl_and_rtl_page_direction() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{
        Block, Inline, LiteraryNode, NodeId, NodeKind, PageDirection, Project, SourceWritingMode,
        Work, WorkMetadata,
    };

    let work = Work {
        metadata: WorkMetadata {
            title: "猫".into(),
            language: Some("ja".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "第一章".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "吾輩は猫である。".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "第二章".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "名前はまだ無い。".into(),
                )])],
                children: Vec::new(),
            },
        ],
        source_page_direction: Some(PageDirection::Rtl),
        source_writing_mode: Some(SourceWritingMode::VerticalRl),
        ..Default::default()
    };
    let proj = Project::from_work(work);
    assert_eq!(proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    let exported = export_docx(
        &proj,
        &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
    )
    .expect("export vertical-rl docx");
    let reimported = DocxImporter
        .import(&exported.bytes)
        .expect("reimport vertical-rl docx");
    assert_eq!(reimported.source_page_direction, Some(PageDirection::Rtl));
    assert_eq!(
        reimported.source_writing_mode,
        Some(SourceWritingMode::VerticalRl)
    );
    let re_proj = Project::from_work(reimported);
    assert_eq!(re_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        re_proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    // Strict OOXML `w:textDirection` values `"rl"` and `"rlV"` must also resolve to
    // VerticalRl + PageDirection::Rtl (alongside transitional `"tbRl"` / `"tbRlV"`).
    for strict_val in ["rl", "rlV"] {
        let body_xml = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>第一章</w:t></w:r></w:p>
    <w:p><w:r><w:t>吾輩は猫である。</w:t></w:r></w:p>
    <w:sectPr><w:textDirection w:val="{strict_val}"/></w:sectPr>"#
        );
        let strict_docx = DocxBuilder::strict().build_with_body(&body_xml);
        let imported = DocxImporter
            .import(&strict_docx)
            .expect("import Strict OOXML vertical-rl docx");
        assert_eq!(
            imported.source_writing_mode,
            Some(SourceWritingMode::VerticalRl),
            "Strict OOXML textDirection={strict_val} must set VerticalRl"
        );
        assert_eq!(
            imported.source_page_direction,
            Some(PageDirection::Rtl),
            "Strict OOXML textDirection={strict_val} must set PageDirection::Rtl"
        );
    }
}

/// A section can bind vertical text on the left. One that names no side is bound on the right.
#[test]
fn docx_vertical_book_keeps_the_side_it_is_bound_on() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{Project, SourceWritingMode};
    use quire_core::testkit::book_diff::assert_same_book;

    let section =
        |gutter: &str| format!(r#"<w:sectPr><w:textDirection w:val="tbRl"/>{gutter}</w:sectPr>"#);
    for (gutters, side) in [
        ([""; 2], PageDirection::Rtl),
        ([r#"<w:rtlGutter/>"#; 2], PageDirection::Rtl),
        ([r#"<w:rtlGutter w:val="0"/>"#; 2], PageDirection::Ltr),
        ([r#"<w:rtlGutter w:val="false"/>"#, ""], PageDirection::Ltr),
        (
            [r#"<w:rtlGutter/>"#, r#"<w:rtlGutter w:val="0"/>"#],
            PageDirection::Rtl,
        ),
    ] {
        let mut builder = DocxBuilder::new();
        builder.set_core_props(Some("Neko"), None, Some("ja"));
        builder.set_styles(standard_styles_xml());
        let [first, last] = gutters.map(section);
        let docx = builder.build_with_body(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
            <w:p><w:pPr>{first}</w:pPr><w:r><w:t>First section.</w:t></w:r></w:p>
            <w:p><w:r><w:t>Last section.</w:t></w:r></w:p>{last}"#
        ));
        let work = DocxImporter.import(&docx).expect("import docx");
        assert_eq!(work.source_page_direction, Some(side), "{gutters:?}");
        assert_eq!(
            work.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );

        let project = Project::from_work(work.clone());
        assert_eq!(project.volumes[0].layout.page_direction, side);
        let args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        let exported = export_docx(&project, &args).expect("export docx");
        let reimported = DocxImporter.import(&exported.bytes).expect("reimport docx");
        assert_same_book(&work, &reimported);
    }
}

/// A book bound on the right can read from left to right, as a translated manga does. The side of
/// the spine sets the margins and leaves the text as it is.
#[test]
fn docx_right_bound_book_keeps_its_left_to_right_text() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{NodeId, Project, SourceWritingMode, TextDirection};
    use quire_core::testkit::book_diff::assert_same_book;
    use std::io::Read;

    let export = |project: &Project| {
        let args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        export_docx(project, &args).expect("export docx").bytes
    };
    let part = |docx: &[u8], name: &str| {
        let mut zip = zip::ZipArchive::new(Cursor::new(docx)).expect("open docx");
        let mut xml = String::new();
        let mut file = zip.by_name(name).expect("part");
        file.read_to_string(&mut xml).expect("UTF-8");
        xml
    };
    /// The left and right margin of page 1, which `w:mirrorMargins` swaps on even pages.
    fn margins(document: &str) -> [&str; 2] {
        let (_, page) = document.split_once("<w:pgMar ").expect("margins");
        ["w:left=\"", "w:right=\""].map(|side| {
            let (_, value) = page.split_once(side).expect("side");
            value.split('"').next().expect("value")
        })
    }

    for language in ["en", "ja"] {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Read me from the left.".into())]),
                    Block::list(true, vec![vec![Inline::Text("Then me.".into())]]),
                ],
                children: Vec::new(),
            }],
            source_writing_mode: Some(SourceWritingMode::HorizontalLtr),
            next_node_id: Some(2),
            ..Work::default()
        };
        work.metadata.title = "Bound on the right".into();
        work.metadata.language = Some(language.into());

        // The layout or the file that the book came from can put the spine on the right.
        let left_bound = Project::from_work(work.clone());
        let mut by_layout = left_bound.clone();
        by_layout.volumes[0].layout.page_direction = PageDirection::Rtl;
        work.source_page_direction = Some(PageDirection::Rtl);
        let by_source = Project::from_work(work.clone());

        let left_document = part(&export(&left_bound), "word/document.xml");
        let [inner, outer] = margins(&left_document);
        assert_ne!(inner, outer);
        for right_bound in [by_source, by_layout] {
            let docx = export(&right_bound);
            let document = part(&docx, "word/document.xml");
            assert_eq!(margins(&document), [outer, inner], "{language}");
            assert!(document.contains("<w:rtlGutter/>"), "{language}");
            assert!(part(&docx, "word/settings.xml").contains("<w:mirrorMargins/>"));
            for name in ["word/document.xml", "word/styles.xml"] {
                for mark in ["<w:bidi/>", "<w:rtl/>", "<w:textDirection"] {
                    assert!(
                        !part(&docx, name).contains(mark),
                        "{language} {name} {mark}"
                    );
                }
            }

            let reimported = DocxImporter.import(&docx).expect("reimport docx");
            assert_same_book(&work, &reimported);
            let layout = &Project::from_work(reimported).volumes[0].layout;
            assert_eq!(layout.page_direction, PageDirection::Rtl, "{language}");
            assert_eq!(layout.text_direction, TextDirection::Ltr, "{language}");
        }
    }
}

#[test]
fn docx_empty_headings_ordered_list_starts_and_page_breaks() {
    use quire_core::model::OrderedListStyle;

    // Empty Heading1 paragraphs split chapters with canonical `title == ""` and localized
    // display labels (`resolved_titles`), plus a structured untitled-headings warning, while
    // deleted empty headings (`<w:del/>` in pPr/rPr) do not create bogus chapters.
    let untitled_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Emma Woodhouse.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/><w:rPr><w:del w:id="1" w:author="ed"/></w:rPr></w:pPr></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Mr Knightley.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Harriet Smith.</w:t></w:r></w:p>
    "#;
    let untitled_docx = DocxBuilder::new().build_with_body(untitled_body);
    let untitled = DocxImporter
        .import(&untitled_docx)
        .expect("import untitled docx");
    let raw_titles: Vec<&str> = untitled.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(raw_titles, vec!["", "", ""]);
    let resolved = untitled.resolved_titles();
    let display_titles: Vec<&str> = untitled
        .tree
        .iter()
        .map(|n| resolved[&n.id].as_str())
        .collect();
    assert_eq!(display_titles, vec!["Chapter 1", "Chapter 2", "Chapter 3"]);
    assert_eq!(
        untitled
            .structure_decision
            .as_ref()
            .map(|d| d.untitled_chapters),
        Some(3)
    );
    assert!(
        untitled
            .import_warnings
            .iter()
            .any(|w| w.contains("untitled")),
        "expected untitled heading warning: {:?}",
        untitled.import_warnings
    );

    // Continuing numId after interrupting paragraph continues numbering (1, 2 -> 3),
    // explicit `<w:start w:val="5"/>` starts at 5, and `lowerLetter` sets LowerAlpha.
    let numbering_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
    <w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="1">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="2">
        <w:lvl w:ilvl="0"><w:start w:val="5"/><w:numFmt w:val="lowerLetter"/></w:lvl>
      </w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
    </w:numbering>"#;
    let list_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Lists</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Step one</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Step two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Interrupting paragraph.</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Step three</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>Option five</w:t></w:r></w:p>
    "#;
    let mut list_builder = DocxBuilder::new();
    list_builder.set_numbering(numbering_xml);
    let list_docx = list_builder.build_with_body(list_body);
    let list_work = DocxImporter.import(&list_docx).expect("import docx lists");
    let blocks = &list_work.tree[0].blocks;
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    assert!(matches!(
        blocks[0],
        Block::List {
            ordered: true,
            start: None,
            ..
        }
    ));
    assert!(matches!(
        blocks[2],
        Block::List {
            ordered: true,
            start: Some(3),
            list_style: None,
            ..
        }
    ));
    assert!(matches!(
        blocks[3],
        Block::List {
            ordered: true,
            start: Some(5),
            list_style: Some(OrderedListStyle::LowerAlpha),
            ..
        }
    ));

    // Mid-paragraph `<w:br w:type="page"/>` and `<w:br w:type="column"/>` (self-closing
    // and paired) insert `Inline::LineBreak` instead of fusing words, while standalone or
    // leading/trailing page breaks do not emit stray empty paragraphs or edge line breaks.
    let br_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Breaks</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/><w:t>Endone.</w:t><w:br w:type="page"/><w:t>Starttwo.</w:t><w:br w:type="page"/></w:r></w:p>
        <w:p><w:r><w:t>Endthree.</w:t><w:br w:type="column"></w:br><w:t>Startfour.</w:t></w:r></w:p>
    "#;
    let br_docx = DocxBuilder::new().build_with_body(br_body);
    let br_work = DocxImporter.import(&br_docx).expect("import docx breaks");
    let br_blocks = &br_work.tree[0].blocks;
    assert_eq!(
        br_blocks.len(),
        2,
        "standalone page-break para stays omitted: {br_blocks:?}"
    );
    assert_eq!(
        br_blocks[0],
        Block::paragraph(vec![
            Inline::Text("Endone.".into()),
            Inline::LineBreak,
            Inline::Text("Starttwo.".into()),
        ])
    );
    assert_eq!(
        br_blocks[1],
        Block::paragraph(vec![
            Inline::Text("Endthree.".into()),
            Inline::LineBreak,
            Inline::Text("Startfour.".into()),
        ])
    );

    // Pure local rule: empty Heading2 below chapter-level Heading1 is dropped and counted in
    // `StructureDecision.dropped_empty_subheadings` rather than creating phantom nested chapters.
    let empty_sub_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr></w:p>
        <w:p><w:r><w:t>Body of chapter one.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr></w:p>
        <w:p><w:r><w:t>Body of chapter two.</w:t></w:r></w:p>
    "#;
    let empty_sub_docx = DocxBuilder::new().build_with_body(empty_sub_body);
    let empty_sub_work = DocxImporter
        .import(&empty_sub_docx)
        .expect("import empty sub docx");
    assert_eq!(
        empty_sub_work
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Chapter One", "Chapter Two"]
    );
    assert_eq!(empty_sub_work.tree[0].blocks.len(), 1);
    assert_eq!(
        empty_sub_work
            .structure_decision
            .as_ref()
            .map(|d| d.dropped_empty_subheadings),
        Some(2)
    );

    // Mixed titled + untitled chapter-level headings split cleanly without global heuristics.
    let mixed_h1_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Prologue</w:t></w:r></w:p>
        <w:p><w:r><w:t>Opening lines.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Body one.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Body two.</w:t></w:r></w:p>
    "#;
    let mixed_h1_docx = DocxBuilder::new().build_with_body(mixed_h1_body);
    let mixed_h1_work = DocxImporter
        .import(&mixed_h1_docx)
        .expect("import mixed h1 docx");
    assert_eq!(
        mixed_h1_work
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Prologue", "", ""]
    );
    assert_eq!(
        mixed_h1_work
            .structure_decision
            .as_ref()
            .map(|d| d.untitled_chapters),
        Some(2)
    );

    // Pure local rule for stray empty Heading1 immediately after titled Heading1: imports with
    // canonical empty title + observable untitled count, and one-step MergeWithPrevious heals it.
    let stray_h1_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Body of chapter one.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Body of chapter two.</w:t></w:r></w:p>
    "#;
    let stray_h1_docx = DocxBuilder::new().build_with_body(stray_h1_body);
    let mut stray_h1_work = DocxImporter
        .import(&stray_h1_docx)
        .expect("import stray h1 docx");
    assert_eq!(
        stray_h1_work
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Chapter One", "", "Chapter Two"]
    );
    assert_eq!(
        stray_h1_work
            .structure_decision
            .as_ref()
            .map(|d| d.untitled_chapters),
        Some(1)
    );
    let untitled_id = stray_h1_work.tree[1].id;
    quire_core::structure::merge_literary_with_previous(&mut stray_h1_work, untitled_id)
        .expect("merge stray untitled chapter into Chapter One");
    assert_eq!(
        stray_h1_work
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Chapter One", "Chapter Two"]
    );
    assert_eq!(stray_h1_work.tree[0].blocks.len(), 1);

    // A stray empty Heading1 before intro in an H2-chaptered book must preserve front matter
    // + all 3 chapters instead of collapsing into one `"Chapter 1"`.
    let stray_h2_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Introductory note.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
        <w:p><w:r><w:t>Body one.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Body two.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter Three</w:t></w:r></w:p>
        <w:p><w:r><w:t>Body three.</w:t></w:r></w:p>
    "#;
    let stray_h2_docx = DocxBuilder::new().build_with_body(stray_h2_body);
    let stray_h2_work = DocxImporter
        .import(&stray_h2_docx)
        .expect("import stray h2 docx");
    assert_eq!(stray_h2_work.tree.len(), 4, "{:?}", stray_h2_work.tree);
    assert_eq!(stray_h2_work.tree[0].kind, NodeKind::FrontMatter);
    assert_eq!(
        stray_h2_work
            .tree
            .iter()
            .skip(1)
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Chapter One", "Chapter Two", "Chapter Three"]
    );

    // All-empty chapters alongside BackMatter (`Colophon`) still split cleanly.
    let colophon_untitled_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Emma Woodhouse.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr></w:p>
        <w:p><w:r><w:t>Mr Knightley.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Colophon</w:t></w:r></w:p>
        <w:p><w:r><w:t>Set in a free typeface.</w:t></w:r></w:p>
    "#;
    let colophon_untitled_docx = DocxBuilder::new().build_with_body(colophon_untitled_body);
    let colophon_untitled = DocxImporter
        .import(&colophon_untitled_docx)
        .expect("import untitled with colophon");
    let colophon_resolved = colophon_untitled.resolved_titles();
    assert_eq!(
        colophon_untitled
            .tree
            .iter()
            .map(|n| (n.kind, n.title.as_str(), colophon_resolved[&n.id].as_str()))
            .collect::<Vec<_>>(),
        vec![
            (NodeKind::Chapter, "", "Chapter 1"),
            (NodeKind::Chapter, "", "Chapter 2"),
            (NodeKind::BackMatter, "Colophon", "Colophon"),
        ]
    );

    // Nested ordered lists ("One / a, b / Two / a, b") under the same `numId` must restart
    // sub-levels (`ilvl=1`) back to `1` (`a., b.`) when the parent level (`ilvl=0`) advances,
    // while honoring `<w:lvlRestart w:val="0"/>` when explicitly set.
    let nested_num_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
    <w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="10">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="11">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:lvlRestart w:val="0"/><w:numFmt w:val="lowerLetter"/></w:lvl>
      </w:abstractNum>
      <w:num w:numId="10"><w:abstractNumId w:val="10"/></w:num>
      <w:num w:numId="11"><w:abstractNumId w:val="11"/></w:num>
    </w:numbering>"#;
    let nested_body = r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Nested</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Sub A</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Sub B</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Sub A2</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Sub B2</w:t></w:r></w:p>
        <w:p><w:r><w:t>Separator.</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="11"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="11"/></w:numPr></w:pPr><w:r><w:t>Keep A</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="11"/></w:numPr></w:pPr><w:r><w:t>Keep B</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="11"/></w:numPr></w:pPr><w:r><w:t>Second</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="11"/></w:numPr></w:pPr><w:r><w:t>Keep C</w:t></w:r></w:p>
    "#;
    let mut nested_builder = DocxBuilder::new();
    nested_builder.set_numbering(nested_num_xml);
    let nested_docx = nested_builder.build_with_body(nested_body);
    let nested_work = DocxImporter
        .import(&nested_docx)
        .expect("import nested lists docx");
    let nb = &nested_work.tree[0].blocks;
    assert_eq!(nb.len(), 9, "{nb:?}");
    // Default OOXML restart: One (1.), a./b. (start=1/None), Two (2.), a./b. (start=1/None).
    assert!(matches!(
        nb[0],
        Block::List {
            ordered: true,
            start: None,
            list_style: None,
            ..
        }
    ));
    assert!(matches!(
        nb[1],
        Block::List {
            ordered: true,
            start: None,
            list_style: Some(OrderedListStyle::LowerAlpha),
            ..
        }
    ));
    assert!(matches!(
        nb[2],
        Block::List {
            ordered: true,
            start: Some(2),
            list_style: None,
            ..
        }
    ));
    assert!(matches!(
        nb[3],
        Block::List {
            ordered: true,
            start: None,
            list_style: Some(OrderedListStyle::LowerAlpha),
            ..
        }
    ));
    // Explicit `<w:lvlRestart w:val="0"/>` continues sub-list at 3 (`c.`).
    assert!(matches!(
        nb[8],
        Block::List {
            ordered: true,
            start: Some(3),
            list_style: Some(OrderedListStyle::LowerAlpha),
            ..
        }
    ));
}

/// A list style that applies `w:num` `num_id`, as Word writes one.
fn numbering_style(style_id: &str, num_id: usize) -> String {
    format!(
        r#"<w:style w:type="numbering" w:customStyle="1" w:styleId="{style_id}">
          <w:name w:val="{style_id}"/>
          <w:pPr><w:numPr><w:numId w:val="{num_id}"/></w:numPr></w:pPr>
        </w:style>"#
    )
}

fn list_paragraph(num_id: usize, ilvl: usize, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="{num_id}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// A chapter title that is in a list too.
fn list_heading(num_id: usize, ilvl: usize, title: &str) -> String {
    list_paragraph(num_id, ilvl, title).replace("<w:pPr>", r#"<w:pPr><w:pStyle w:val="Heading1"/>"#)
}

/// The paragraph with its mark deleted under Track Changes.
fn with_deleted_mark(paragraph: &str) -> String {
    paragraph.replace(
        "</w:pPr>",
        r#"<w:rPr><w:del w:id="1" w:author="ed"/></w:rPr></w:pPr>"#,
    )
}

/// A level that counts from 1. `extra` goes between its number format and its text.
fn numbering_level(ilvl: usize, format: &str, extra: &str, text: &str) -> String {
    format!(
        r#"<w:lvl w:ilvl="{ilvl}"><w:start w:val="1"/><w:numFmt w:val="{format}"/>{extra}<w:lvlText w:val="{text}"/></w:lvl>"#
    )
}

/// `w:num` 1, whose definition holds `levels`.
fn numbering_list(levels: &str) -> String {
    format!(
        r#"<w:abstractNum w:abstractNumId="1">{levels}</w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#
    )
}

fn import_with_numbering(numbering: &str, body: &str) -> Work {
    let mut builder = DocxBuilder::new();
    builder.set_styles(standard_styles_xml());
    builder.set_numbering(numbering);
    DocxImporter
        .import(&builder.build_with_body(body))
        .expect("import a numbered document")
}

/// The titles, headings and list items of a book in reading order, with the numbers they show.
fn numbered_lines(nodes: &[LiteraryNode]) -> Vec<String> {
    let mut lines = Vec::new();
    for node in nodes {
        lines.push(node.title.clone());
        for block in &node.blocks {
            match block {
                Block::Heading { content, .. } => lines.push(collect_plain(content)),
                Block::List {
                    ordered,
                    items,
                    start,
                    list_style,
                } => lines.extend(items.iter().enumerate().map(|(n, item)| {
                    let number = Block::list_item_prefix(*ordered, *start, *list_style, n);
                    number + &collect_plain(item)
                })),
                _ => {}
            }
        }
        lines.extend(numbered_lines(&node.children));
    }
    lines
}

/// A run that holds the picture of the relationship `rel_id`.
fn picture_run(rel_id: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline><wp:docPr id="1" name="Plate"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="{rel_id}"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

#[test]
fn docx_named_list_styles_give_their_levels_to_lists_and_headings() {
    use quire_core::model::OrderedListStyle;

    let styles = [
        numbering_style("Steps", 1),
        numbering_style("Dots", 2),
        numbering_style("Chapters", 3),
        r#"<w:style w:type="paragraph" w:styleId="Heading1">
          <w:name w:val="heading 1"/>
          <w:pPr><w:numPr><w:numId w:val="13"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr>
        </w:style>"#
            .to_string(),
    ];
    let numbering = r#"
      <w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/><w:styleLink w:val="Steps"/>
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="1"><w:styleLink w:val="Dots"/>
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="-"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="2"><w:styleLink w:val="Chapters"/>
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="Chapter %1:"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="10"><w:multiLevelType w:val="multilevel"/><w:numStyleLink w:val="Steps"/></w:abstractNum>
      <w:abstractNum w:abstractNumId="11"><w:numStyleLink w:val="Dots"/></w:abstractNum>
      <w:abstractNum w:abstractNumId="12"><w:numStyleLink w:val="Chapters"/></w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
      <w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num>
      <w:num w:numId="11"><w:abstractNumId w:val="10"/></w:num>
      <w:num w:numId="12"><w:abstractNumId w:val="11"/></w:num>
      <w:num w:numId="13"><w:abstractNumId w:val="12"/></w:num>
      <w:num w:numId="14"><w:abstractNumId w:val="10"/>
        <w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/></w:lvlOverride>
      </w:num>"#;
    let heading = |title: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{title}</w:t></w:r></w:p>"#
        )
    };
    let body = [
        heading("Setup"),
        list_paragraph(11, 0, "Unpack"),
        list_paragraph(11, 1, "Check"),
        list_paragraph(12, 0, "Note"),
        heading("Use"),
        list_paragraph(14, 0, "Start late"),
    ];
    let mut builder = DocxBuilder::new();
    builder.set_styles(&styles.concat());
    builder.set_numbering(numbering);
    let work = DocxImporter
        .import(&builder.build_with_body(&body.concat()))
        .expect("import named list styles");

    let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["Chapter 1: Setup", "Chapter 2: Use"]);
    let item = |text: &str| vec![vec![Inline::Text(text.into())]];
    assert_eq!(
        work.tree[0].blocks,
        [
            Block::ordered_list(item("Unpack"), None, Some(OrderedListStyle::UpperRoman)),
            Block::ordered_list(item("Check"), None, Some(OrderedListStyle::LowerAlpha)),
            Block::list(false, item("Note")),
        ]
    );
    assert_eq!(
        work.tree[1].blocks,
        [Block::ordered_list(
            item("Start late"),
            Some(4),
            Some(OrderedListStyle::UpperRoman)
        )]
    );
}

#[test]
fn docx_lists_read_the_same_through_list_styles_as_from_their_own_definitions() {
    use quire_core::testkit::{SeededRng, book_diff::assert_same_book, run_seeded};

    fn level(rng: &mut SeededRng, ilvl: usize) -> String {
        let start = 1 + rng.range(6);
        let format = rng.choose(&["decimal", "lowerLetter", "upperRoman", "bullet", "none"]);
        let text = rng.choose(&["%1.", "%1.%2", "Part %1", "%2)", ""]);
        let restart = rng.choose(&["", "<w:lvlRestart w:val=\"0\"/>"]);
        format!(
            "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"{format}\"/>\
             {restart}<w:lvlText w:val=\"{text}\"/></w:lvl>"
        )
    }

    run_seeded("docx_named_list_styles", 96, |_seed, rng| {
        const LEVELS: usize = 3;
        let definitions: Vec<String> = (0..3)
            .map(|_| (0..LEVELS).map(|ilvl| level(rng, ilvl)).collect())
            .collect();
        let lists: Vec<(usize, String)> = (0..5)
            .map(|_| {
                let mut overrides = String::new();
                for ilvl in 0..LEVELS {
                    if rng.bool_pct(40) {
                        let mut inner = String::new();
                        if rng.bool_pct(70) {
                            let start = 1 + rng.range(9);
                            inner.push_str(&format!("<w:startOverride w:val=\"{start}\"/>"));
                        }
                        if rng.bool_pct(30) {
                            inner.push_str(&level(rng, ilvl));
                        }
                        overrides.push_str(&format!(
                            "<w:lvlOverride w:ilvl=\"{ilvl}\">{inner}</w:lvlOverride>"
                        ));
                    }
                }
                (rng.range(definitions.len()), overrides)
            })
            .collect();
        let body: String = (0..12 + rng.range(20))
            .map(|n| {
                let (num_id, ilvl) = (1 + rng.range(lists.len()), rng.range(LEVELS));
                match rng.range(5) {
                    0 => format!("<w:p><w:r><w:t>Between {n}.</w:t></w:r></w:p>"),
                    1 => list_heading(num_id, ilvl, &format!("Title {n}")),
                    _ => list_paragraph(num_id, ilvl, &format!("Item {n}")),
                }
            })
            .collect();

        // Each `w:num` of the document finds its levels `styles_between` list styles away.
        let import = |styles_between: usize| {
            let mut sheet = standard_styles_xml().to_string();
            let mut abstract_nums = String::new();
            let mut nums = String::new();
            for (d, levels) in definitions.iter().enumerate() {
                for hop in 0..=styles_between {
                    let id = 100 * (d + 1) + hop;
                    let name = |hop: usize| format!("List{d}Style{hop}");
                    let owns = if hop < styles_between {
                        // The style `hop` applies this `w:num`, and the next definition links to it.
                        sheet.push_str(&numbering_style(&name(hop), id));
                        nums.push_str(&format!(
                            "<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"{id}\"/></w:num>"
                        ));
                        format!("<w:styleLink w:val=\"{}\"/>", name(hop))
                    } else {
                        String::new()
                    };
                    let content = match hop {
                        0 => format!("{owns}{levels}"),
                        _ => format!("<w:numStyleLink w:val=\"{}\"/>", name(hop - 1)),
                    };
                    abstract_nums.push_str(&format!(
                        "<w:abstractNum w:abstractNumId=\"{id}\">{content}</w:abstractNum>"
                    ));
                }
            }
            for (n, (d, overrides)) in lists.iter().enumerate() {
                let id = 100 * (d + 1) + styles_between;
                nums.push_str(&format!(
                    "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{id}\"/>{overrides}</w:num>",
                    n + 1
                ));
            }
            let mut builder = DocxBuilder::new();
            builder.set_styles(&sheet);
            builder.set_numbering(&format!("{abstract_nums}{nums}"));
            DocxImporter
                .import(&builder.build_with_body(&body))
                .expect("import lists")
        };
        let own_levels = import(0);
        for styles_between in 1..=3 {
            assert_same_book(&own_levels, &import(styles_between));
        }
    });
}

#[test]
fn docx_list_styles_that_link_in_a_circle_keep_the_list() {
    for (first, second) in [("A", "A"), ("A", "B")] {
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!(
            "{}{}",
            numbering_style("A", if first == second { 1 } else { 2 }),
            numbering_style("B", 1)
        ));
        builder.set_numbering(&format!(
            r#"<w:abstractNum w:abstractNumId="1"><w:numStyleLink w:val="{first}"/></w:abstractNum>
            <w:abstractNum w:abstractNumId="2"><w:numStyleLink w:val="{second}"/></w:abstractNum>
            <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
            <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>"#
        ));
        let body = [
            list_paragraph(1, 0, "One"),
            list_paragraph(1, 0, "Two"),
            list_heading(1, 0, "Title"),
            "<w:p><w:r><w:t>Text.</w:t></w:r></w:p>".to_string(),
        ];
        let work = DocxImporter
            .import(&builder.build_with_body(&body.concat()))
            .expect("import circular list styles");
        assert_eq!(
            work.tree[0].blocks,
            [Block::list(
                false,
                vec![
                    vec![Inline::Text("One".into())],
                    vec![Inline::Text("Two".into())]
                ]
            )]
        );
        assert_eq!(work.tree[1].title, "Title");
    }
}

/// Word keeps the level of a heading style in the list, so that the style names only the list.
#[test]
fn docx_headings_are_on_the_level_that_names_their_style() {
    const LIST: &str = r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#;
    let levels = [
        numbering_level(0, "decimal", r#"<w:pStyle w:val="Heading1"/>"#, "%1"),
        numbering_level(1, "decimal", r#"<w:pStyle w:val="Heading2"/>"#, "%1.%2"),
    ]
    .concat();
    let through_a_list_style = format!(
        r#"{}
        <w:abstractNum w:abstractNumId="2"><w:styleLink w:val="Outline"/>{levels}</w:abstractNum>
        <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>"#,
        numbering_list(r#"<w:numStyleLink w:val="Outline"/>"#)
    );
    // Only the last paragraph sets a level of its own, which goes before the one of its style.
    let own_level = LIST.replace("<w:numPr>", r#"<w:numPr><w:ilvl w:val="1"/>"#);
    let titles = [
        ("Heading1", "One", None),
        ("Heading2", "Two", None),
        ("Heading1", "Three", None),
        ("Scene", "Four", None),
        ("Scene", "Five", None),
        ("Heading2", "Six", None),
        ("Heading1", "Seven", None),
        ("Heading1", "Eight", Some(own_level.as_str())),
    ];
    for numbering in [numbering_list(&levels), through_a_list_style] {
        for (in_style, in_paragraph) in [(LIST, ""), ("", LIST)] {
            let heading_style = |n: usize| {
                format!(
                    r#"<w:style w:type="paragraph" w:styleId="Heading{n}">
                      <w:name w:val="heading {n}"/>
                      <w:pPr>{in_style}<w:outlineLvl w:val="{}"/></w:pPr>
                    </w:style>"#,
                    n - 1
                )
            };
            let styles = [
                heading_style(1),
                heading_style(2),
                r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Scene">
                  <w:name w:val="Scene"/><w:basedOn w:val="Heading2"/>
                </w:style>"#
                    .to_string(),
                numbering_style("Outline", 2),
            ];
            let body: String = titles
                .iter()
                .map(|(style, title, own_level)| {
                    let list = own_level.unwrap_or(in_paragraph);
                    format!(
                        r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{list}</w:pPr><w:r><w:t>{title}</w:t></w:r></w:p>
                        <w:p><w:r><w:t>Text.</w:t></w:r></w:p>"#
                    )
                })
                .collect();
            let mut builder = DocxBuilder::new();
            builder.set_styles(&styles.concat());
            builder.set_numbering(&numbering);
            let work = DocxImporter
                .import(&builder.build_with_body(&body))
                .expect("import numbered headings");
            assert_eq!(
                numbered_lines(&work.tree),
                [
                    "1 One",
                    "1.1 Two",
                    "2 Three",
                    "2.1 Four",
                    "2.2 Five",
                    "2.3 Six",
                    "3 Seven",
                    "3.1 Eight"
                ]
            );
        }
    }
}

#[test]
fn docx_headings_and_list_paragraphs_of_one_list_count_together() {
    let numbering = numbering_list(&numbering_level(0, "decimal", "", "%1"));
    let title = |text: &str| list_heading(1, 0, text);
    let item = |text: &str| list_paragraph(1, 0, text);

    let body = [title("First"), item("Step"), title("Second")].concat();
    assert_eq!(
        numbered_lines(&import_with_numbering(&numbering, &body).tree),
        ["1 First", "2. Step", "3 Second"]
    );

    // The list goes on after a title that took one of its numbers.
    let body = [
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Start</w:t></w:r></w:p>"#
            .to_string(),
        item("a"),
        item("b"),
        title("Middle"),
        item("c"),
        item("d"),
    ]
    .concat();
    assert_eq!(
        numbered_lines(&import_with_numbering(&numbering, &body).tree),
        ["Start", "1. a", "2. b", "3 Middle", "4. c", "5. d"]
    );
}

/// `w:lvlRestart` holds the last level, counted from 1, that makes a deeper one start again.
#[test]
fn docx_heading_levels_start_again_only_after_the_levels_the_list_names() {
    let restart = |level: usize| format!(r#"<w:lvlRestart w:val="{level}"/>"#);
    let two = [0, 1, 0, 1].as_slice();
    let three = [0, 1, 2, 1, 2, 0, 1, 2].as_slice();
    for (outline, of_the_deepest, expected) in [
        (two, String::new(), "1 1.1 2 2.1"),
        (two, restart(0), "1 1.1 2 2.2"),
        (three, String::new(), "1 1.1 1.1.1 1.2 1.2.1 2 2.1 2.1.1"),
        (three, restart(2), "1 1.1 1.1.1 1.2 1.2.1 2 2.1 2.1.1"),
        (three, restart(1), "1 1.1 1.1.1 1.2 1.2.2 2 2.1 2.1.1"),
        (three, restart(0), "1 1.1 1.1.1 1.2 1.2.2 2 2.1 2.1.3"),
    ] {
        let deepest = *outline.iter().max().expect("levels");
        let levels: String = (0..=deepest)
            .map(|ilvl| {
                let extra = if ilvl == deepest {
                    &*of_the_deepest
                } else {
                    ""
                };
                let text: Vec<String> = (1..=ilvl + 1).map(|n| format!("%{n}")).collect();
                numbering_level(ilvl, "decimal", extra, &text.join("."))
            })
            .collect();
        let body: String = outline
            .iter()
            .map(|&ilvl| list_heading(1, ilvl, ""))
            .collect();
        let work = import_with_numbering(&numbering_list(&levels), &body);
        assert_eq!(
            numbered_lines(&work.tree).join(" "),
            expected,
            "{of_the_deepest}"
        );
    }
}

/// The number of a paragraph follows from the ones before it in the same list, whatever they hold:
/// it is one more for each on its level since the last that made the level start again.
#[test]
fn docx_every_paragraph_that_the_book_keeps_counts_in_its_list() {
    use quire_core::testkit::run_seeded;

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Title,
        Item,
        Cell,
        Picture,
        Caption,
        Prose,
        EmptyItem,
        DeletedTitle,
    }
    struct Level {
        start: usize,
        /// The list sets `start` in place of its definition.
        overridden: bool,
        is_bullet: bool,
        restart: Option<usize>,
    }
    const LEVELS: usize = 4;

    /// A table with the paragraph in its first cell, or in a table inside that cell.
    fn in_a_cell(paragraph: String, nested: bool) -> String {
        let table = |cell: &str| {
            let side = "<w:p><w:r><w:t>Side</w:t></w:r></w:p>";
            format!("<w:tbl><w:tr><w:tc>{cell}</w:tc><w:tc>{side}</w:tc></w:tr></w:tbl>")
        };
        if nested {
            table(&format!("{}<w:p/>", table(&paragraph)))
        } else {
            table(&paragraph)
        }
    }

    run_seeded("docx_numbers_of_a_shared_list", 160, |_seed, rng| {
        let lists: Vec<Vec<Level>> = (0..2)
            .map(|_| {
                (0..LEVELS)
                    .map(|_| Level {
                        start: 1 + rng.range(5),
                        overridden: rng.bool_pct(30),
                        is_bullet: rng.bool_pct(20),
                        restart: rng.bool_pct(50).then(|| rng.range(LEVELS + 1)),
                    })
                    .collect()
            })
            .collect();
        let (mut definitions, mut nums) = (String::new(), String::new());
        for (list, levels) in lists.iter().enumerate() {
            let id = list + 1;
            let (mut inner, mut overrides) = (String::new(), String::new());
            for (ilvl, level) in levels.iter().enumerate() {
                let format = if level.is_bullet { "bullet" } else { "decimal" };
                let restart = level
                    .restart
                    .map_or(String::new(), |k| format!(r#"<w:lvlRestart w:val="{k}"/>"#));
                let start = if level.overridden {
                    overrides.push_str(&format!(
                        r#"<w:lvlOverride w:ilvl="{ilvl}"><w:startOverride w:val="{}"/></w:lvlOverride>"#,
                        level.start
                    ));
                    90
                } else {
                    level.start
                };
                inner.push_str(
                    &numbering_level(ilvl, format, &restart, &format!("%{}", ilvl + 1)).replace(
                        r#"<w:start w:val="1"/>"#,
                        &format!(r#"<w:start w:val="{start}"/>"#),
                    ),
                );
            }
            definitions.push_str(&format!(
                r#"<w:abstractNum w:abstractNumId="{id}">{inner}</w:abstractNum>"#
            ));
            nums.push_str(&format!(
                r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/>{overrides}</w:num>"#
            ));
        }

        // The number of the last of `counted`, or `None` for a bullet.
        let number = |counted: &[(usize, usize)]| {
            let &(list, ilvl) = counted.last().expect("a counted paragraph");
            let level = &lists[list][ilvl];
            let starts_again = |shallower: usize| level.restart.is_none_or(|k| shallower < k);
            let on_this_level = counted
                .iter()
                .rev()
                .filter(|(other, _)| *other == list)
                .take_while(|(_, other)| *other >= ilvl || !starts_again(*other))
                .filter(|(_, other)| *other == ilvl)
                .count();
            (!level.is_bullet).then(|| level.start + on_this_level - 1)
        };

        let mut body = String::from(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Start</w:t></w:r></w:p>"#,
        );
        let mut expected = vec!["Start".to_string()];
        let mut counted: Vec<(usize, usize)> = Vec::new();
        for n in 0..16 + rng.range(24) {
            let kind = *rng.choose(&[
                Kind::Title,
                Kind::Title,
                Kind::Item,
                Kind::Item,
                Kind::Item,
                Kind::Cell,
                Kind::Picture,
                Kind::Caption,
                Kind::Prose,
                Kind::EmptyItem,
                Kind::DeletedTitle,
            ]);
            let (list, ilvl) = (rng.range(lists.len()), rng.range(LEVELS));
            let paragraph = |text: &str| list_paragraph(list + 1, ilvl, text);
            let picture = picture_run("rPlate");
            body.push_str(&match kind {
                Kind::Title => list_heading(list + 1, ilvl, &format!("Title {n}")),
                Kind::Item => paragraph(&format!("Item {n}")),
                Kind::Cell => in_a_cell(paragraph("Cell"), rng.bool_pct(40)),
                Kind::Picture => paragraph("").replace("<w:r><w:t></w:t></w:r>", &picture),
                Kind::Caption => {
                    let caption = paragraph("Caption")
                        .replace("<w:pPr>", r#"<w:pPr><w:pStyle w:val="Caption"/>"#);
                    format!("<w:p>{picture}</w:p>{caption}")
                }
                Kind::Prose => format!("<w:p><w:r><w:t>Between {n}.</w:t></w:r></w:p>"),
                Kind::EmptyItem => match rng.range(3) {
                    0 => paragraph(""),
                    tables => in_a_cell(paragraph(""), tables == 2),
                },
                Kind::DeletedTitle => with_deleted_mark(&list_heading(list + 1, ilvl, "")),
            });
            if !matches!(kind, Kind::Prose | Kind::EmptyItem | Kind::DeletedTitle) {
                counted.push((list, ilvl));
            }
            if matches!(kind, Kind::Title | Kind::Item) {
                expected.push(match (kind, number(&counted)) {
                    (Kind::Title, Some(number)) => format!("{number} Title {n}"),
                    (Kind::Title, None) => format!("Title {n}"),
                    (_, Some(number)) => format!("{number}. Item {n}"),
                    (_, None) => format!("• Item {n}"),
                });
            }
        }

        let mut builder = DocxBuilder::new();
        builder.set_styles(standard_styles_xml());
        builder.set_numbering(&format!("{definitions}{nums}"));
        builder.add_entry("word/media/plate.png", tiny_png());
        builder.add_doc_rel("rPlate", TRANS_IMAGE_REL, "media/plate.png", false);
        let work = DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import a shared list");
        assert_eq!(numbered_lines(&work.tree), expected);
    });
}

/// Only a number that the list writes gives an empty heading its title. Without one the heading
/// stays untitled, and the book shows a label in its own language.
#[test]
fn docx_empty_headings_without_a_number_to_show_stay_untitled() {
    const TEXT: &str = "<w:p><w:r><w:t>Text.</w:t></w:r></w:p>";
    let level = |format: &str, text: &str| numbering_list(&numbering_level(0, format, "", text));
    let heading = list_heading(1, 0, "");
    let import = |numbering: Option<&str>, headings: &[&str]| {
        let mut builder = DocxBuilder::new();
        builder.set_core_props(Some("Livro"), None, Some("pt-BR"));
        builder.set_styles(&format!(
            "{}{}",
            standard_styles_xml(),
            numbering_style("Circle", 1)
        ));
        if let Some(numbering) = numbering {
            builder.set_numbering(numbering);
        }
        let body: String = headings.iter().flat_map(|h| [*h, TEXT]).collect();
        DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import empty headings")
    };
    let untitled = |work: &Work| {
        let decision = work.structure_decision.as_ref().expect("structure");
        let warned = work.import_warnings.iter().any(|w| w.contains("untitled"));
        assert_eq!(warned, decision.untitled_chapters > 0);
        decision.untitled_chapters
    };

    for (why, numbering) in [
        ("no numbering part", None),
        (
            "no such list",
            Some(level("decimal", "%1").replace("<w:num w:numId=\"1\"", "<w:num w:numId=\"2\"")),
        ),
        (
            "a list without a definition",
            Some(r#"<w:num w:numId="1"><w:abstractNumId w:val="9"/></w:num>"#.to_string()),
        ),
        ("a definition without levels", Some(numbering_list(""))),
        (
            "a definition without this level",
            Some(numbering_list(&numbering_level(1, "decimal", "", "%2"))),
        ),
        (
            "a list style that links to itself",
            Some(numbering_list(r#"<w:numStyleLink w:val="Circle"/>"#)),
        ),
        ("a level that shows no number", Some(level("none", ""))),
        ("a bullet", Some(level("bullet", "•"))),
        ("a blank number", Some(level("decimal", " "))),
    ] {
        let work = import(numbering.as_deref(), &[&heading, &heading]);
        assert_eq!(numbered_lines(&work.tree), ["", ""], "{why}");
        assert_eq!(untitled(&work), 2, "{why}");
        let titles = work.resolved_titles();
        let shown = work.tree.iter().map(|node| titles[&node.id].as_str());
        assert_eq!(Vec::from_iter(shown), ["Capítulo 1", "Capítulo 2"], "{why}");
    }

    // A heading deleted together with its mark is not in the book, and takes no number.
    let deleted = with_deleted_mark(&heading);
    let numbering = level("decimal", "Chapter %1");
    for headings in [
        [&heading, &heading].as_slice(),
        &[&heading, &deleted, &heading],
    ] {
        let headings: Vec<&str> = headings.iter().map(|h| h.as_str()).collect();
        let work = import(Some(&numbering), &headings);
        assert_eq!(numbered_lines(&work.tree), ["Chapter 1", "Chapter 2"]);
        assert_eq!(untitled(&work), 0);
    }
}

/// Two long style IDs can differ only at the end. One that is too long to keep names nothing,
/// where the start of it would name another style.
#[test]
fn docx_styles_with_ids_too_long_to_keep_never_stand_for_another() {
    use quire_core::model::OrderedListStyle;

    // One ID of 255 bytes, and two of 258 bytes that start with it.
    let ids = |glyph: &str| {
        let kept = glyph.repeat(85);
        [kept.clone(), format!("{kept}一"), format!("{kept}二")]
    };
    let (paragraphs, runs, lists) = (ids("章"), ids("字"), ids("表"));
    assert_eq!(
        [255, 258, 258],
        [0, 1, 2].map(|n: usize| paragraphs[n].len())
    );

    let mut numbering = String::new();
    for (n, format) in ["upperRoman", "decimal", "lowerLetter"].iter().enumerate() {
        let (own, linked, style) = (1 + n, 11 + n, &lists[n]);
        let level = numbering_level(0, format, "", "%1.");
        numbering.push_str(&format!(
            r#"<w:abstractNum w:abstractNumId="{own}"><w:styleLink w:val="{style}"/>{level}</w:abstractNum>
            <w:abstractNum w:abstractNumId="{linked}"><w:numStyleLink w:val="{style}"/></w:abstractNum>
            <w:num w:numId="{own}"><w:abstractNumId w:val="{own}"/></w:num>
            <w:num w:numId="{linked}"><w:abstractNumId w:val="{linked}"/></w:num>"#
        ));
    }
    let paragraph = |style: &str, run_style: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{run_style}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body: String = (0..3)
        .flat_map(|n| {
            [
                paragraph(&paragraphs[n], &runs[n], "Styled"),
                paragraph(&format!("Based{n}"), "", "Based"),
                list_paragraph(11 + n, 0, "Item"),
            ]
        })
        .collect();

    let item = || vec![vec![Inline::Text("Item".into())]];
    let text = |s: &str| Inline::Text(s.into());
    let plain = [
        Block::paragraph(vec![text("Styled")]),
        Block::paragraph(vec![text("Based")]),
        Block::list(false, item()),
    ];
    let centered = |content| Block::aligned_paragraph(vec![content], Some(TextAlign::Center));
    let kept = [
        centered(Inline::Strong(vec![text("Styled")])),
        centered(text("Based")),
        Block::ordered_list(item(), None, Some(OrderedListStyle::UpperRoman)),
    ];
    let expected = [kept, plain.clone(), plain].concat();

    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut styles = standard_styles_xml().to_string();
        for n in order {
            let (jc, mark) = [("center", "b"), ("right", "i"), ("both", "vanish")][n];
            styles.push_str(&format!(
                r#"<w:style w:type="paragraph" w:styleId="{}"><w:name w:val="P{n}"/><w:pPr><w:jc w:val="{jc}"/></w:pPr></w:style>
                <w:style w:type="paragraph" w:styleId="Based{n}"><w:name w:val="B{n}"/><w:basedOn w:val="{}"/></w:style>
                <w:style w:type="character" w:styleId="{}"><w:name w:val="R{n}"/><w:rPr><w:{mark}/></w:rPr></w:style>
                {}"#,
                paragraphs[n],
                paragraphs[n],
                runs[n],
                numbering_style(&lists[n], 1 + n)
            ));
        }
        let mut builder = DocxBuilder::new();
        builder.set_styles(&styles);
        builder.set_numbering(&numbering);
        let work = DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import long style IDs");
        assert_eq!(work.tree[0].blocks, expected, "{order:?}");
    }
}

/// The same holds for the lists, pictures and notes of a document.
#[test]
fn docx_lists_pictures_and_notes_with_ids_too_long_to_keep_never_stand_for_another() {
    let digits = |count: usize| "1234567890".repeat(7)[..count].to_string();
    let [kept_list, long_list] = [16, 17].map(digits);
    let [kept_note, long_note] = [64, 65].map(digits);
    let [kept_picture, long_picture] = [256, 257].map(|count| "r".repeat(count));
    let other_png = {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(3, 3, image::Rgb([200, 0, 0]))
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    };

    for kept_first in [true, false] {
        let in_order = |kept: String, long: String| {
            if kept_first {
                kept + &long
            } else {
                long + &kept
            }
        };
        let num = |id: &str, definition: usize| {
            format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{definition}"/></w:num>"#)
        };
        let note = |id: &str, text: &str| {
            format!(
                r#"<w:footnote w:id="{id}"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:footnote>"#
            )
        };
        let mut builder = DocxBuilder::new();
        builder.set_styles(standard_styles_xml());
        builder.set_numbering(&format!(
            r#"<w:abstractNum w:abstractNumId="1">{}</w:abstractNum>
            <w:abstractNum w:abstractNumId="2">{}</w:abstractNum>{}"#,
            numbering_level(0, "decimal", "", "%1."),
            numbering_level(0, "bullet", "", "•"),
            in_order(num(&kept_list, 1), num(&long_list, 2)),
        ));
        builder.add_entry(
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{}</w:footnotes>"#,
                in_order(note(&kept_note, "Kept."), note(&long_note, "Other."))
            ),
        );
        builder.add_doc_rel("rNotes", TRANS_FOOTNOTES_REL, "footnotes.xml", false);
        builder.add_entry("word/media/kept.png", tiny_png());
        builder.add_entry("word/media/other.png", other_png.clone());
        let mut pictures = [(&kept_picture, "kept"), (&long_picture, "other")];
        if !kept_first {
            pictures.reverse();
        }
        for (id, name) in pictures {
            builder.add_doc_rel(id, TRANS_IMAGE_REL, &format!("media/{name}.png"), false);
        }

        let mut body = String::new();
        for (list, picture, note) in [
            (&kept_list, &kept_picture, &kept_note),
            (&long_list, &long_picture, &long_note),
        ] {
            let list = list.parse().expect("list ID");
            body.push_str(&format!(
                r#"{}<w:p>{}</w:p><w:p><w:r><w:t>Noted</w:t></w:r><w:r><w:footnoteReference w:id="{note}"/></w:r></w:p>"#,
                list_paragraph(list, 0, "Line"),
                picture_run(picture),
            ));
        }
        let work = DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import long IDs");

        let text = |s: &str| Inline::Text(s.into());
        let blocks = &work.tree[0].blocks;
        assert_eq!(blocks.len(), 5, "{blocks:?}");
        assert_eq!(
            blocks[0],
            Block::ordered_list(
                vec![vec![text("Line")]],
                None,
                Some(quire_core::model::OrderedListStyle::Decimal)
            )
        );
        let Block::Image { asset_id, .. } = &blocks[1] else {
            panic!("expected the picture: {blocks:?}");
        };
        let picture = work.assets.get(asset_id).expect("asset");
        assert_eq!(picture.bytes, tiny_png());
        let noted = Inline::Footnote(vec![text("Kept.")]);
        assert_eq!(blocks[2], Block::paragraph(vec![text("Noted"), noted]));
        assert_eq!(blocks[3], Block::paragraph(vec![text("Line")]));
        assert_eq!(blocks[4], Block::paragraph(vec![text("Noted")]));
        let warnings = &work.structured_import_warnings;
        let is_missing_image =
            |detail: &WarningDetail| matches!(detail, WarningDetail::ImportMissingImage { .. });
        assert!(
            warnings
                .iter()
                .any(|w| w.detail.as_ref().is_some_and(is_missing_image)),
            "{warnings:?}"
        );
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("unresolved footnote reference")),
            "{:?}",
            work.import_warnings
        );
    }
}

/// A picture that names no usable relationship is reported once. It never takes the picture of the
/// relationship that its ID only starts with.
#[test]
fn docx_pictures_without_a_usable_id_are_reported_once() {
    // An ID that starts with one the document has. Its end is past the part that a value is cut to.
    let too_long = |id: &str| format!("{id}&#{}50;", "0".repeat(4_096));
    let long = too_long("r1");
    let drawing = |blips: &str| {
        format!(
            r#"<w:drawing><wp:inline><wp:docPr id="1" descr="A map&#10;&#10;of the coast"/><a:graphic><a:graphicData><pic:pic><pic:blipFill>{blips}</pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#
        )
    };
    let unnamed = |blip: &str| format!(r#"<w:drawing><wp:inline>{blip}</wp:inline></w:drawing>"#);
    let vml = |data: &str| format!(r#"<w:pict><v:shape>{data}</v:shape></w:pict>"#);
    let svg =
        |id: &str| format!(r#"<a:extLst><a:ext><asvg:svgBlip r:embed="{id}"/></a:ext></a:extLst>"#);
    let (map, blip, data) = (
        Some("A map of the coast"),
        Some("a:blip"),
        Some("v:imagedata"),
    );
    for (picture, reported) in [
        (drawing(r#"<a:blip r:embed="r1"/>"#), None),
        (drawing(r#"<a:blip/>"#), map),
        (drawing(r#"<a:blip r:embed=""/>"#), map),
        (drawing(r#"<a:blip r:embed="" r:link=""/>"#), map),
        (drawing(&format!(r#"<a:blip r:embed="{long}"/>"#)), map),
        (drawing(&format!(r#"<a:blip r:link="{long}"/>"#)), map),
        (
            drawing(&format!(r#"<a:blip r:embed="">{}</a:blip>"#, svg(&long))),
            map,
        ),
        // One that can be used is enough.
        (
            drawing(&format!(r#"<a:blip r:embed="r1">{}</a:blip>"#, svg(""))),
            None,
        ),
        (
            drawing(&format!(r#"<a:blip r:embed="">{}</a:blip>"#, svg("r1"))),
            None,
        ),
        (unnamed(r#"<a:blip/>"#), blip),
        (unnamed(r#"<a:blip r:embed=""/>"#), blip),
        (vml(r#"<v:imagedata r:id="r1"/>"#), None),
        (vml(r#"<v:imagedata o:relid="r1"/>"#), None),
        (vml(r#"<v:imagedata/>"#), data),
        (vml(r#"<v:imagedata r:id=""/>"#), data),
        (
            vml(r#"<v:imagedata r:id="" o:title="Coast"/>"#),
            Some("Coast"),
        ),
        (vml(&format!(r#"<v:imagedata r:id="{long}"/>"#)), data),
        (vml(&format!(r#"<v:imagedata o:relid="{long}"/>"#)), data),
    ] {
        let mut builder = DocxBuilder::new();
        builder.add_entry("word/media/other.png", tiny_png());
        builder.add_doc_rel("r1", TRANS_IMAGE_REL, "media/other.png", false);
        let docx = builder.build_with_body(&format!(
            r#"<w:p><w:r><w:t>Before.</w:t></w:r></w:p><w:p><w:r>{picture}</w:r></w:p>"#
        ));
        let work = DocxImporter.import(&docx).expect("import docx");
        let pictures = work.tree[0]
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::Image { .. }))
            .count();
        assert_eq!(pictures, usize::from(reported.is_none()), "{picture:.300}");
        let missing: Vec<&str> = work
            .structured_import_warnings
            .iter()
            .filter_map(|w| match &w.detail {
                Some(WarningDetail::ImportMissingImage { image_path, .. }) => {
                    Some(image_path.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(missing, Vec::from_iter(reported), "{picture:.300}");
    }
}

/// The same holds for the notes: a reference without a usable ID takes no other note, and says so.
#[test]
fn docx_note_references_without_a_usable_id_are_reported_once() {
    let long = format!("1&#{}50;", "0".repeat(4_096));
    let (found, plain) = ("Text[Another note.]", "Text");
    for (kind, rel, id, text, reported) in [
        ("footnote", TRANS_FOOTNOTES_REL, "1", found, None),
        ("footnote", TRANS_FOOTNOTES_REL, "2", plain, Some(Some("2"))),
        ("footnote", TRANS_FOOTNOTES_REL, "", plain, Some(None)),
        ("footnote", TRANS_FOOTNOTES_REL, &long, plain, Some(None)),
        ("endnote", TRANS_ENDNOTES_REL, "1", found, None),
        ("endnote", TRANS_ENDNOTES_REL, "2", plain, Some(Some("2"))),
        ("endnote", TRANS_ENDNOTES_REL, "", plain, Some(None)),
        ("endnote", TRANS_ENDNOTES_REL, &long, plain, Some(None)),
        // The separators that Word adds are no notes.
        ("footnote", TRANS_FOOTNOTES_REL, "0", plain, None),
        ("endnote", TRANS_ENDNOTES_REL, "-1", plain, None),
    ] {
        let mut builder = DocxBuilder::new();
        builder.add_entry(
            "word/notes.xml",
            format!(
                r#"<w:{kind}s xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:{kind} w:id="1"><w:p><w:r><w:t>Another note.</w:t></w:r></w:p></w:{kind}></w:{kind}s>"#
            ),
        );
        builder.add_doc_rel("rNotes", rel, "notes.xml", false);
        let docx = builder.build_with_body(&format!(
            r#"<w:p><w:r><w:t>Text</w:t></w:r><w:r><w:{kind}Reference w:id="{id}"/></w:r></w:p>"#
        ));
        let work = DocxImporter.import(&docx).expect("import docx");
        let Block::Paragraph { content, .. } = &work.tree[0].blocks[0] else {
            panic!("expected a paragraph: {:?}", work.tree);
        };
        assert_eq!(collect_plain(content), text, "{kind} {id:.40}");
        let unresolved: Vec<WarningDetail> = work
            .structured_import_warnings
            .into_iter()
            .filter_map(|w| w.detail)
            .filter(|d| matches!(d, WarningDetail::DocxUnresolvedNote { .. }))
            .collect();
        let expected = reported.map(|id| WarningDetail::DocxUnresolvedNote {
            endnote: kind == "endnote",
            id: id.map(String::from),
        });
        assert_eq!(unresolved, Vec::from_iter(expected), "{kind} {id:.40}");
    }
}

/// What the import says about the pictures that it left out.
fn lost_pictures(work: &Work) -> Vec<&str> {
    work.structured_import_warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(WarningDetail::ImportMissingImage { image_path, .. }) => Some(image_path.as_str()),
            Some(WarningDetail::ImportRemoteImageOmitted { url, .. }) => Some(url.as_str()),
            _ => w
                .message
                .contains("unreadable image")
                .then_some("unreadable"),
        })
        .collect()
}

fn count_pictures(work: &Work) -> usize {
    let blocks = work.tree.iter().flat_map(|n| &n.blocks);
    blocks.filter(|b| matches!(b, Block::Image { .. })).count()
}

/// The formats of the pictures that the import could not show, and how many there are.
fn unsupported_pictures(work: &Work) -> Option<(&str, usize)> {
    work.structured_import_warnings
        .iter()
        .find_map(|w| match &w.detail {
            Some(WarningDetail::DocxUnsupportedMedia { formats, count }) => {
                Some((formats.as_str(), *count))
            }
            _ => None,
        })
}

const REMOTE_PICTURE: &str = "https://example.com/map.png";

fn drawing(uri: &str, blip: &str) -> String {
    format!(
        r#"<w:drawing><wp:inline><wp:docPr id="1" descr="A map"/><a:graphic><a:graphicData uri="{uri}"><pic:pic><pic:blipFill><a:blip {blip}/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    )
}

fn picture(blip: &str) -> String {
    drawing("picture", blip)
}

fn vml_picture(id: &str) -> String {
    format!(r#"<w:pict><v:shape><v:imagedata {id}/></v:shape></w:pict>"#)
}

/// One `mc:AlternateContent` that holds `forms`, the last of them as its `mc:Fallback`.
fn alternate(forms: &[String]) -> String {
    let (fallback, choices) = forms.split_last().expect("a fallback");
    let choices: String = choices
        .iter()
        .map(|form| format!(r#"<mc:Choice Requires="wps">{form}</mc:Choice>"#))
        .collect();
    format!(
        "<mc:AlternateContent>{choices}<mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"
    )
}

fn in_run(content: &str) -> String {
    format!("<w:r>{content}</w:r>")
}

fn in_paragraph(content: &str) -> String {
    format!("<w:p>{content}</w:p>")
}

/// One body for each place where `forms`, each the content of a run, can stand as the forms of one
/// thing: inside a run, between runs, and between paragraphs.
fn alternate_at_every_level(forms: &[String]) -> [String; 3] {
    let runs: Vec<String> = forms.iter().map(|form| in_run(form)).collect();
    let paragraphs: Vec<String> = runs.iter().map(|run| in_paragraph(run)).collect();
    [
        in_paragraph(&in_run(&alternate(forms))),
        in_paragraph(&alternate(&runs)),
        alternate(&paragraphs),
    ]
}

/// Imports `body` with one relationship for each way that a picture can turn out.
fn import_with_pictures(body: &str) -> Work {
    let mut builder = DocxBuilder::new();
    builder.add_entry("word/media/good.png", tiny_png());
    builder.add_entry("word/media/bad.png", b"no picture".to_vec());
    builder.add_entry("word/media/map.emf", b"EMF_BYTES".to_vec());
    builder.add_doc_rel("rGood", TRANS_IMAGE_REL, "media/good.png", false);
    builder.add_doc_rel("rBad", TRANS_IMAGE_REL, "media/bad.png", false);
    builder.add_doc_rel("rEmf", TRANS_IMAGE_REL, "media/map.emf", false);
    builder.add_doc_rel("rGone", TRANS_IMAGE_REL, "media/gone.png", false);
    builder.add_doc_rel("rRemote", TRANS_IMAGE_REL, REMOTE_PICTURE, true);
    DocxImporter
        .import(&builder.build_with_body(body))
        .expect("import docx")
}

/// Word writes one picture in several forms for older readers. It is lost only when no form gives
/// it, and is then reported once, wherever in the paragraph the forms stand.
#[test]
fn docx_picture_in_several_forms_is_reported_once_when_every_form_fails() {
    const GONE: &str = "word/media/gone.png";
    let forms = |choice: &str, fallback: &str| alternate(&[choice.into(), fallback.into()]);
    let good = r#"r:embed="rGood""#;
    let gone = r#"r:embed="rGone""#;
    let vml = vml_picture;
    let good_vml = vml(r#"r:id="rGood""#);
    for (choice, fallback, pictures, lost) in [
        // The second form gives the picture that the first one lacks.
        (picture(""), good_vml.clone(), 1, vec![]),
        (picture(gone), good_vml.clone(), 1, vec![]),
        (picture(r#"r:embed="rBad""#), good_vml.clone(), 1, vec![]),
        (picture(r#"r:link="rRemote""#), good_vml.clone(), 1, vec![]),
        (
            drawing("wordprocessingGroup", ""),
            good_vml.clone(),
            1,
            vec![],
        ),
        (forms(&picture(""), &vml("")), good_vml.clone(), 1, vec![]),
        // None gives it.
        (picture(""), vml(""), 0, vec!["A map"]),
        (picture(gone), vml(r#"r:id="rGone""#), 0, vec![GONE]),
        (picture(r#"r:embed="rBad""#), vml(""), 0, vec!["unreadable"]),
        (
            picture(r#"r:link="rRemote""#),
            vml(""),
            0,
            vec![REMOTE_PICTURE],
        ),
        (String::new(), vml(""), 0, vec!["v:imagedata"]),
        (picture(""), String::new(), 0, vec!["A map"]),
        (forms(&picture(""), &vml("")), vml(""), 0, vec!["A map"]),
        // The first form stands, also with one of its pictures missing.
        (picture(good), vml(""), 1, vec![]),
        (picture(good) + &picture(gone), good_vml, 1, vec![GONE]),
    ] {
        for body in alternate_at_every_level(&[choice, fallback]) {
            let work =
                import_with_pictures(&format!("<w:p><w:r><w:t>Before.</w:t></w:r></w:p>{body}"));
            assert_eq!(count_pictures(&work), pictures, "{body}");
            assert_eq!(lost_pictures(&work), lost, "{body}");
        }
    }
}

/// A picture in a format that the book cannot show is a lost picture like any other: the next form
/// gets its turn, and the format is reported only for the form that stands, or when none does.
#[test]
fn docx_picture_in_an_unsupported_format_gives_way_to_the_next_form() {
    const GONE: &str = "word/media/gone.png";
    const EMF: Option<(&str, usize)> = Some(("EMF", 1));
    let good = picture(r#"r:embed="rGood""#);
    let good_vml = vml_picture(r#"r:id="rGood""#);
    let gone = picture(r#"r:embed="rGone""#);
    let emf = picture(r#"r:embed="rEmf""#);
    let emf_vml = vml_picture(r#"r:id="rEmf""#);
    let none = String::new;
    for (forms, pictures, lost, unsupported) in [
        // A later form gives the picture.
        (
            vec![emf.clone(), good.clone(), good_vml.clone()],
            1,
            vec![],
            None,
        ),
        (vec![emf.clone(), none(), good_vml.clone()], 1, vec![], None),
        (
            vec![alternate(&[emf.clone(), emf_vml.clone()]), good_vml.clone()],
            1,
            vec![],
            None,
        ),
        // None gives it, and the first loss stands for them all.
        (vec![emf.clone(), none()], 0, vec![], EMF),
        (vec![none(), emf_vml.clone()], 0, vec![], EMF),
        (vec![emf.clone(), emf_vml.clone()], 0, vec![], EMF),
        (vec![emf.clone(), gone.clone()], 0, vec![], EMF),
        (vec![gone, emf.clone()], 0, vec![GONE], None),
        (
            vec![alternate(&[emf.clone(), emf_vml]), none()],
            0,
            vec![],
            EMF,
        ),
        // The first form stands with what it has, and says which picture it lacks.
        (vec![good.clone() + &emf, good_vml], 1, vec![], EMF),
        (
            vec![format!("<w:t>Map</w:t>{emf}"), "<w:t>Map</w:t>".into()],
            0,
            vec![],
            EMF,
        ),
    ] {
        for body in alternate_at_every_level(&forms) {
            // The outcome is the same whether or not the import has met the file before, and
            // whatever paragraph comes before the forms.
            for (before, met) in [
                (in_paragraph("<w:r><w:t>Before.</w:t></w:r>"), 0),
                (
                    in_paragraph(&in_run(&format!("<w:t>Before.</w:t>{emf}"))),
                    1,
                ),
                (
                    in_paragraph(
                        "<w:pPr><w:rPr><w:del/></w:rPr></w:pPr><w:r><w:t>Joined.</w:t></w:r>",
                    ),
                    0,
                ),
            ] {
                let work = import_with_pictures(&format!("{before}{body}"));
                assert_eq!(count_pictures(&work), pictures, "{before}{body}");
                assert_eq!(lost_pictures(&work), lost, "{before}{body}");
                let count = met + unsupported.map_or(0, |(_, count)| count);
                assert_eq!(
                    unsupported_pictures(&work),
                    (count > 0).then_some(("EMF", count)),
                    "{before}{body}"
                );
                let text: String = work.tree[0].blocks.iter().map(Block::plain_text).collect();
                let has_text = body.contains("Map");
                assert_eq!(
                    text.matches("Map").count(),
                    usize::from(has_text),
                    "{before}{body}"
                );
            }
        }
    }
}

/// A paragraph that the import holds back, or joins to what comes before it, is content all the
/// same, so the form that has it stands.
#[test]
fn docx_form_whose_paragraph_is_held_back_or_joined_is_taken_once() {
    let deleted_mark = "<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>";
    let drop_cap = r#"<w:pPr><w:framePr w:dropCap="drop"/></w:pPr>"#;
    let caption = r#"<w:pPr><w:pStyle w:val="Caption"/></w:pPr>"#;
    let map = in_run("<w:t>Map</w:t>");
    let before = "<w:r><w:t>Before.</w:t></w:r>";
    let good = in_run(&picture(r#"r:embed="rGood""#));
    for (first, form) in [
        (before.to_string(), format!("{deleted_mark}{map}")),
        (before.to_string(), format!("{drop_cap}{map}")),
        (format!("{deleted_mark}{before}"), map.clone()),
        (
            format!("{deleted_mark}{before}"),
            format!("{deleted_mark}{map}"),
        ),
        (good, format!("{caption}{map}")),
    ] {
        let form = in_paragraph(&form);
        let body = in_paragraph(&first) + &alternate(&[form.clone(), form.clone(), form]);
        let work = import_with_pictures(&body);
        let text: String = work.tree[0].blocks.iter().map(Block::plain_text).collect();
        assert_eq!(text.matches("Map").count(), 1, "{body}: {text}");
    }
}

/// A paragraph of spaces whose mark was deleted gives the book nothing of its own, so a form that
/// has no more than that leaves the picture to the next one. The space still parts the words on
/// either side of it.
#[test]
fn docx_form_of_spaces_with_a_deleted_mark_gives_way_to_the_next_form() {
    let deleted_mark = "<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>";
    let gone = in_run(&picture(r#"r:embed="rGone""#));
    let good = in_paragraph(&in_run(&picture(r#"r:embed="rGood""#)));
    let held_back = in_paragraph(&format!("{deleted_mark}<w:r><w:t>Before.</w:t></w:r>"));
    let after = in_paragraph("<w:r><w:t>After.</w:t></w:r>");
    let text = |work: &Work| -> Vec<String> {
        let blocks = work.tree[0].blocks.iter().map(Block::plain_text);
        let texts = blocks.map(|text| text.trim().to_string());
        texts.filter(|text| !text.is_empty()).collect()
    };
    for spaces in [
        "<w:r><w:tab/></w:r>",
        r#"<w:r><w:t xml:space="preserve">  </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:tab/></w:r><w:r><w:br/></w:r>"#,
    ] {
        let blank = format!("{deleted_mark}{spaces}");
        let forms = alternate(&[in_paragraph(&format!("{blank}{gone}")), good.clone()]);
        for before in ["", &held_back] {
            let work = import_with_pictures(&format!("{before}{forms}"));
            assert_eq!(count_pictures(&work), 1, "{before}{forms}");
            assert!(lost_pictures(&work).is_empty(), "{before}{forms}");
        }
        // With any words of its own, the first form stands.
        let words = in_paragraph(&format!("{blank}<w:r><w:t>Map</w:t></w:r>{gone}"));
        let work = import_with_pictures(&alternate(&[words, good.clone()]));
        assert_eq!(text(&work), ["Map"], "{spaces}");
        assert_eq!(count_pictures(&work), 0, "{spaces}");
    }
    let tab = in_paragraph(&format!("{deleted_mark}<w:r><w:tab/></w:r>"));
    let work = import_with_pictures(&format!("{held_back}{tab}{after}"));
    assert_eq!(text(&work), ["Before. After."]);
}

/// An `mc:AlternateContent` inside another one ends only itself, also where the import reads
/// properties or nothing at all. The outer one still takes one form.
#[test]
fn docx_alternate_content_nested_anywhere_leaves_the_outer_one_open() {
    let nested = alternate(&["<w:color/>".into(), "<w:color/>".into(), "<w:shd/>".into()]);
    let content = format!("<w:t>Map</w:t>{}", picture(r#"r:embed="rGood""#));
    let run = in_run(&content);
    let runs = [
        format!("<w:r><w:rPr>{nested}</w:rPr>{content}</w:r>"),
        format!("<w:r><w:rPr><w:rPrChange>{nested}</w:rPrChange></w:rPr>{content}</w:r>"),
        format!("<w:r>{nested}{content}</w:r>"),
        format!("{nested}{run}"),
        format!("<w:sdt><w:sdtPr>{nested}</w:sdtPr><w:sdtContent>{run}</w:sdtContent></w:sdt>"),
        format!("<w:del>{nested}</w:del>{run}"),
        format!("<m:oMath>{nested}</m:oMath>{run}"),
        format!(
            "<w:r><w:pict><v:textbox><w:txbxContent>{nested}</w:txbxContent></v:textbox></w:pict></w:r>{run}"
        ),
        format!("<w:r><w:drawing>{nested}</w:drawing></w:r>{run}"),
    ];
    let paragraph = in_paragraph(&run);
    let table = |tbl: &str, row: &str, cell: &str| {
        format!("<w:tbl>{tbl}<w:tr>{row}<w:tc>{cell}{paragraph}</w:tc></w:tr></w:tbl>")
    };
    let paragraphs = [
        format!("<w:p><w:pPr>{nested}</w:pPr>{run}</w:p>"),
        format!("<w:p><w:pPr><w:rPr>{nested}</w:rPr></w:pPr>{run}</w:p>"),
        format!("<w:p><w:pPr><w:sectPr>{nested}</w:sectPr></w:pPr>{run}</w:p>"),
        format!("<w:sectPr>{nested}</w:sectPr>{paragraph}"),
        format!("{nested}{paragraph}"),
        table(&format!("<w:tblPr>{nested}</w:tblPr>"), "", ""),
        table("", &format!("<w:trPr>{nested}</w:trPr>"), ""),
        table("", "", &format!("<w:tcPr>{nested}</w:tcPr>")),
    ];
    let in_every_form = |form: &String| alternate(&[form.clone(), form.clone(), form.clone()]);
    let bodies = runs
        .iter()
        .flat_map(|run| {
            [
                in_paragraph(&in_every_form(run)),
                in_every_form(&in_paragraph(run)),
            ]
        })
        .chain(paragraphs.iter().map(in_every_form));
    for body in bodies {
        let work = import_with_pictures(&body);
        let text: String = work.tree[0].blocks.iter().map(Block::plain_text).collect();
        assert_eq!(text.matches("Map").count(), 1, "{body}");
        assert_eq!(count_pictures(&work), 1, "{body}");
    }
}

/// A file that a picture could do without is reported for the first picture that needs it, and
/// only once.
#[test]
fn docx_lost_file_is_reported_for_the_first_picture_that_needs_it() {
    let picture = |raster: &str| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="{raster}"><a:extLst><a:ext><asvg:svgBlip r:embed="rSvg"/></a:ext></a:extLst></a:blip></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        )
    };
    for (svg, lost) in [
        (None, "word/media/map.svg"),
        (Some("no picture"), "unreadable"),
    ] {
        for (rasters, pictures, reported) in [
            (&["rPng"][..], 1, vec![]),
            (&["rPng", "rPng"], 2, vec![]),
            (&["rPng", ""], 1, vec![lost]),
            (&["", "rPng"], 1, vec![lost]),
            (&["rPng", "", ""], 1, vec![lost]),
        ] {
            let mut builder = DocxBuilder::new();
            builder.add_entry("word/media/map.png", tiny_png());
            if let Some(svg) = svg {
                builder.add_entry("word/media/map.svg", svg.as_bytes().to_vec());
            }
            builder.add_doc_rel("rPng", TRANS_IMAGE_REL, "media/map.png", false);
            builder.add_doc_rel("rSvg", TRANS_IMAGE_REL, "media/map.svg", false);
            let body: String = rasters.iter().map(|raster| picture(raster)).collect();
            let docx =
                builder.build_with_body(&format!("<w:p><w:r><w:t>Before.</w:t></w:r></w:p>{body}"));
            let work = DocxImporter.import(&docx).expect("import docx");
            assert_eq!(count_pictures(&work), pictures, "{rasters:?}");
            assert_eq!(lost_pictures(&work), reported, "{svg:?} {rasters:?}");
        }
    }
}

#[test]
fn seeded_docx_paragraph_and_run_sequences_import_without_panic() {
    use quire_core::testkit::run_seeded;

    const BLOCKS: &[&str] = &[
        "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Chapter Heading</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Plain prose paragraph.</w:t></w:r></w:p>",
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r><w:r><w:t xml:space=\"preserve\"> and </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>italic</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>Note</w:t></w:r><w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:t>1</w:t></w:r></w:p>",
        "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t>* * *</w:t></w:r></w:p>",
        "<w:p/>",
    ];

    run_seeded("docx_paragraph_sequences", 16, |_seed, rng| {
        let mut body = String::from(BLOCKS[0]);
        let count = 4 + rng.range(12);
        for _ in 0..count {
            body.push_str(rng.choose(BLOCKS));
        }
        body.push_str("<w:p><w:r><w:t>Closing line.</w:t></w:r></w:p>");
        let docx = DocxBuilder::new().build_with_body(&body);
        let work = DocxImporter
            .import(&docx)
            .expect("randomized well-formed DOCX must import cleanly");
        assert!(
            !work.reading_order_nodes().is_empty(),
            "imported DOCX must produce at least one reading-order node"
        );
    });
}

#[test]
fn markdown_and_docx_outline_parity_and_docx_export_roundtrip() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::importer::{MarkdownImporter, StructurePolicy};
    use quire_core::model::{LiteraryNode, NodeKind, Project};
    use quire_core::testkit::run_seeded;

    #[derive(Clone, Debug)]
    enum OutlineOp {
        Heading(u8, String),
        Para(String),
    }

    fn render_md(ops: &[OutlineOp]) -> String {
        let mut s = String::new();
        for op in ops {
            match op {
                OutlineOp::Heading(lvl, title) => {
                    for _ in 0..*lvl {
                        s.push('#');
                    }
                    if !title.is_empty() {
                        s.push(' ');
                        s.push_str(title);
                    }
                    s.push_str("\n\n");
                }
                OutlineOp::Para(text) => {
                    s.push_str(text);
                    s.push_str("\n\n");
                }
            }
        }
        s
    }

    fn render_docx_body(ops: &[OutlineOp]) -> String {
        let mut xml = String::new();
        for op in ops {
            match op {
                OutlineOp::Heading(lvl, title) => {
                    if title.is_empty() {
                        xml.push_str(&format!(
                            "<w:p><w:pPr><w:pStyle w:val=\"Heading{lvl}\"/></w:pPr></w:p>"
                        ));
                    } else {
                        xml.push_str(&format!(
                            "<w:p><w:pPr><w:pStyle w:val=\"Heading{lvl}\"/></w:pPr><w:r><w:t>{title}</w:t></w:r></w:p>"
                        ));
                    }
                }
                OutlineOp::Para(text) => {
                    xml.push_str(&format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"));
                }
            }
        }
        xml
    }

    fn tree_signature(nodes: &[LiteraryNode]) -> Vec<(NodeKind, String, usize, usize)> {
        let mut out = Vec::new();
        fn walk(nodes: &[LiteraryNode], out: &mut Vec<(NodeKind, String, usize, usize)>) {
            for n in nodes {
                out.push((n.kind, n.title.clone(), n.blocks.len(), n.children.len()));
                walk(&n.children, out);
            }
        }
        walk(nodes, &mut out);
        out
    }

    const TITLES: &[&str] = &[
        "", "", "Prologue", "Colophon", "One", "Two", "Three", "Part A",
    ];
    const POLICIES: &[StructurePolicy] = &[
        StructurePolicy::Auto,
        StructurePolicy::H1PartsH2Chapters,
        StructurePolicy::H1Chapters,
        StructurePolicy::H2Chapters,
        StructurePolicy::SingleChapter,
    ];

    // 1. Seeded Markdown == DOCX parity across all heading levels, untitled nodes, and policies.
    run_seeded("md_docx_outline_parity", 100, |seed, rng| {
        let len = 3 + rng.range(10);
        let mut ops = Vec::with_capacity(len + 1);
        let mut para_count = 0usize;
        for _ in 0..len {
            if rng.bool_pct(55) {
                let lvl = (1 + rng.range(3)) as u8;
                let title = (*rng.choose(TITLES)).to_string();
                ops.push(OutlineOp::Heading(lvl, title));
            } else {
                para_count += 1;
                ops.push(OutlineOp::Para(format!("Para {seed:x} {para_count}.")));
            }
        }
        if para_count == 0 {
            ops.push(OutlineOp::Para(format!("Tail {seed:x}.")));
        }

        let policy = *rng.choose(POLICIES);
        let md = render_md(&ops);
        let docx = DocxBuilder::new().build_with_body(&render_docx_body(&ops));

        let md_work = MarkdownImporter
            .import_with_policy(md.as_bytes(), policy)
            .expect("import parity markdown");
        let docx_work = DocxImporter
            .import_with_policy(&docx, policy)
            .expect("import parity docx");

        assert_eq!(
            tree_signature(&md_work.tree),
            tree_signature(&docx_work.tree),
            "Markdown and DOCX trees diverged for policy={policy:?}, ops={ops:?}"
        );
        let md_dec = md_work.structure_decision.as_ref().unwrap();
        let docx_dec = docx_work.structure_decision.as_ref().unwrap();
        assert_eq!(md_dec.part_level, docx_dec.part_level);
        assert_eq!(md_dec.chapter_level, docx_dec.chapter_level);
        assert_eq!(md_dec.part_count, docx_dec.part_count);
        assert_eq!(md_dec.chapter_count, docx_dec.chapter_count);
        assert_eq!(md_dec.untitled_chapters, docx_dec.untitled_chapters);
        assert_eq!(md_dec.untitled_parts, docx_dec.untitled_parts);
        assert_eq!(
            md_dec.dropped_empty_subheadings,
            docx_dec.dropped_empty_subheadings
        );
        assert_eq!(
            md_dec.dropped_empty_sections,
            docx_dec.dropped_empty_sections
        );
        assert_eq!(md_dec.preamble, docx_dec.preamble);

        // 2. DOCX export -> DOCX re-import preserves exact tree signature & untitled canonical titles.
        if seed % 2 == 0 {
            let mut export_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
            export_args.include_excluded = true;
            let exported = export_docx(&Project::from_work(docx_work.clone()), &export_args)
                .expect("export docx");
            let reimported = DocxImporter
                .import_with_policy(&exported.bytes, StructurePolicy::Auto)
                .expect("reimport exported docx");
            assert_eq!(
                tree_signature(&docx_work.tree),
                tree_signature(&reimported.tree),
                "DOCX export round-trip altered tree signature for seed 0x{seed:x}"
            );
        }
    });

    // 3. Explicit metadata title parity: differing explicit title + single leading H1 + two H2s
    //    never flips the split tier between Markdown and DOCX; both split on H2 and preserve H1.
    let md_diff_title = concat!(
        "---\n",
        "title: Hidden Metadata Title\n",
        "---\n\n",
        "# Visible Book Title\n\n",
        "## Chapter One\n\nFirst body.\n\n",
        "## Chapter Two\n\nSecond body.\n",
    );
    let mut b_diff = DocxBuilder::new();
    b_diff.set_core_props(Some("Hidden Metadata Title"), None, None);
    b_diff.set_styles(standard_styles_xml());
    let docx_diff = b_diff.build_with_body(
        r#"
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Visible Book Title</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
        <w:p><w:r><w:t>First body.</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Chapter Two</w:t></w:r></w:p>
        <w:p><w:r><w:t>Second body.</w:t></w:r></w:p>
        "#,
    );
    let md_diff_work = MarkdownImporter
        .import_with_policy(md_diff_title.as_bytes(), StructurePolicy::Auto)
        .expect("import md differing explicit title");
    let docx_diff_work = DocxImporter
        .import_with_policy(&docx_diff, StructurePolicy::Auto)
        .expect("import docx differing explicit title");
    assert_eq!(
        tree_signature(&md_diff_work.tree),
        tree_signature(&docx_diff_work.tree)
    );
    assert_eq!(
        md_diff_work
            .structure_decision
            .as_ref()
            .unwrap()
            .chapter_level,
        Some(2)
    );
    assert_eq!(
        docx_diff_work
            .structure_decision
            .as_ref()
            .unwrap()
            .chapter_level,
        Some(2)
    );

    // 4. Quire-styled DOCX records non-zero heading_counts under Auto and honors explicit policies.
    let mut quire_export_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    quire_export_args.include_excluded = true;
    let quire_docx = export_docx(&Project::from_work(docx_diff_work), &quire_export_args)
        .expect("export quire-styled docx");
    let auto_quire = DocxImporter
        .import_with_policy(&quire_docx.bytes, StructurePolicy::Auto)
        .expect("import quire-styled docx with Auto");
    let auto_dec = auto_quire.structure_decision.as_ref().unwrap();
    assert_eq!(auto_dec.split_rule, ImportSplitRule::DocxQuireStyles);
    assert!(
        auto_dec.heading_counts.iter().sum::<usize>() >= 2,
        "Quire-styled DOCX must record truthful heading_counts: {auto_dec:?}"
    );
    let single_quire = DocxImporter
        .import_with_policy(&quire_docx.bytes, StructurePolicy::SingleChapter)
        .expect("import quire-styled docx with explicit SingleChapter policy");
    let single_dec = single_quire.structure_decision.as_ref().unwrap();
    assert_eq!(single_dec.policy, StructurePolicy::SingleChapter);
    assert_eq!(single_dec.split_rule, ImportSplitRule::SingleChapter);
    assert_eq!(single_quire.tree.len(), 1);

    // Explicit H1Chapters on a flat Quire-exported DOCX (chapters at outlineLvl 0 with H2 subheadings)
    // preserves the chapter boundaries instead of collapsing them under a hardcoded level-2 mapping.
    let flat_md = "# One\n\nBody one.\n\n## Scene A\n\nScene body.\n\n# Two\n\nBody two.\n";
    let flat_work = MarkdownImporter
        .import_with_policy(flat_md.as_bytes(), StructurePolicy::H1Chapters)
        .expect("import flat markdown");
    let flat_quire_docx = export_docx(&Project::from_work(flat_work), &quire_export_args)
        .expect("export flat quire-styled docx");
    let flat_h1_reimport = DocxImporter
        .import_with_policy(&flat_quire_docx.bytes, StructurePolicy::H1Chapters)
        .expect("reimport flat quire docx with H1Chapters");
    assert_eq!(flat_h1_reimport.tree.len(), 2);
    assert_eq!(flat_h1_reimport.tree[0].title, "One");
    assert_eq!(flat_h1_reimport.tree[1].title, "Two");
}

/// Paragraphs in a code style (by style id or by name, as pandoc and Word write them) become
/// preformatted text: consecutive ones merge into one block, one line per paragraph and per
/// `<w:br/>`, with every leading and inner space kept, tabs expanded to the tab stops, and an
/// empty one kept as a blank line inside the block. Any other paragraph ends the block, and a
/// paragraph in a non-code style keeps today's reading.
#[test]
fn code_styled_paragraphs_become_one_preformatted_block() {
    use quire_core::model::plain_lines;
    use quire_core::testkit::run_seeded;
    // (style id, style name) pairs that name a code style one way or the other.
    const CODE_STYLES: &[(&str, &str)] = &[
        ("SourceCode", "Source Code"),
        ("HTMLPreformatted", "HTML Preformatted"),
        ("Code", "Code"),
        ("Style12", "Source Code"),
        ("MyListing", "HTML Preformatted"),
    ];
    const LINES: &[&str] = &[
        "public class Customer {",
        "    private final String id;",
        "\tif (a < b && c > d) {",
        "def run(self):",
        "        return  x  ==  1",
        "someVeryLongIdentifierNameThatKeepsGoingWithoutAnyBreakOpportunity()",
        "}",
    ];
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let run = |text: &str| {
        format!(
            r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
            escape(text)
        )
    };
    run_seeded("docx_code_paragraphs", 48, |_seed, rng| {
        let (style_id, style_name) = *rng.choose(CODE_STYLES);
        let styles = format!(
            r#"{}<w:style w:type="paragraph" w:styleId="{style_id}"><w:name w:val="{style_name}"/></w:style>"#,
            standard_styles_xml()
        );
        let mut body = String::from(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Listings</w:t></w:r></w:p><w:p><w:r><w:t>Before.</w:t></w:r></w:p>"#,
        );
        let mut expected: Vec<Vec<String>> = Vec::new();
        for _ in 0..1 + rng.range(3) {
            let mut lines: Vec<String> = Vec::new();
            for _ in 0..1 + rng.range(4) {
                // One paragraph: one or more lines joined by `<w:br/>`, or an empty paragraph.
                if !lines.is_empty() && rng.bool_pct(15) {
                    body.push_str(&format!(
                        r#"<w:p><w:pPr><w:pStyle w:val="{style_id}"/></w:pPr></w:p>"#
                    ));
                    lines.push(String::new());
                    continue;
                }
                let count = 1 + rng.range(3);
                let mut runs = String::new();
                for idx in 0..count {
                    if idx > 0 {
                        runs.push_str("<w:r><w:br/></w:r>");
                    }
                    let line = *rng.choose(LINES);
                    runs.push_str(&run(line));
                    lines.push(quire_core::model::expand_tabs(line).into_owned());
                }
                body.push_str(&format!(
                    r#"<w:p><w:pPr><w:pStyle w:val="{style_id}"/></w:pPr>{runs}</w:p>"#
                ));
            }
            while lines.last().is_some_and(String::is_empty) {
                lines.pop();
            }
            expected.push(lines);
            body.push_str("<w:p><w:r><w:t>Between.</w:t></w:r></w:p>");
        }
        let mut b = DocxBuilder::new();
        b.set_styles(&styles);
        let work = DocxImporter
            .import(&b.build_with_body(&body))
            .expect("import code paragraphs");
        let blocks: Vec<&Block> = work.tree.iter().flat_map(|n| &n.blocks).collect();
        let got: Vec<Vec<String>> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Preformatted { content, language } => {
                    assert_eq!(language, &None);
                    Some(plain_lines(content))
                }
                _ => None,
            })
            .collect();
        assert_eq!(got, expected, "{style_id}/{style_name}: {blocks:?}");
        let prose = blocks
            .iter()
            .filter(|b| matches!(b, Block::Paragraph { .. }))
            .count();
        assert_eq!(prose, 1 + expected.len(), "{blocks:?}");
    });

    // A non-code style keeps the prose reading: leading spaces trimmed, no preformatted block.
    let mut b = DocxBuilder::new();
    b.set_styles(standard_styles_xml());
    let work = DocxImporter
        .import(&b.build_with_body(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr>{}</w:p>"#,
            run("    indented prose")
        )))
        .expect("import quote");
    let blocks: Vec<&Block> = work.tree.iter().flat_map(|n| &n.blocks).collect();
    assert!(
        !blocks
            .iter()
            .any(|b| matches!(b, Block::Preformatted { .. })),
        "{blocks:?}"
    );
}

/// A preformatted block, at the top level or in a blockquote, exports to DOCX as code paragraphs
/// and imports back with the same lines, spaces, blank lines, and per-line emphasis. DOCX has no
/// place for the language, so it comes back empty.
#[test]
fn docx_export_round_trips_preformatted_blocks() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{LiteraryNode, NodeId, Project, Work};
    use quire_core::testkit::run_seeded;
    let words = [
        "fn main() {",
        "}",
        "a < b && c > d",
        "\"quoted\"",
        "x  =  1;",
        "someVeryLongIdentifierNameWithoutAnyBreak",
    ];
    run_seeded("docx_preformatted_roundtrip", 32, |_seed, rng| {
        let mut blocks = vec![Block::paragraph(vec![Inline::Text("Before.".into())])];
        let mut expected = blocks.clone();
        for _ in 0..1 + rng.range(3) {
            let mut content = Vec::new();
            let line_count = 1 + rng.range(6);
            for idx in 0..line_count {
                if idx > 0 {
                    content.push(Inline::LineBreak);
                }
                if idx > 0 && idx + 1 < line_count && rng.bool_pct(20) {
                    continue;
                }
                let indent = " ".repeat(rng.range(9));
                let word = words[rng.range(words.len())].to_string();
                if rng.bool_pct(25) {
                    if !indent.is_empty() {
                        content.push(Inline::Text(indent));
                    }
                    content.push(Inline::Emphasis(vec![Inline::Text(word)]));
                } else {
                    content.push(Inline::Text(format!("{indent}{word}")));
                }
            }
            let quoted = rng.bool_pct(30);
            let wrap = |block: Block| {
                if quoted {
                    Block::BlockQuote(vec![block])
                } else {
                    block
                }
            };
            blocks.push(wrap(Block::Preformatted {
                content: content.clone(),
                language: rng.bool_pct(50).then(|| "rust".to_string()),
            }));
            expected.push(wrap(Block::Preformatted {
                content,
                language: None,
            }));
            let between = Block::paragraph(vec![Inline::Text("Between.".into())]);
            blocks.push(between.clone());
            expected.push(between);
        }
        let mut work = Work::default();
        work.metadata.title = "Code Book".into();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Listings".into(),
            blocks,
            children: Vec::new(),
        });
        work.next_node_id = Some(2);
        let exported = export_docx(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export docx");
        let reimported = DocxImporter.import(&exported.bytes).expect("reimport docx");
        assert_eq!(reimported.tree.len(), 1);
        assert_eq!(reimported.tree[0].blocks, expected);
    });
}

/// The export shows the glyph the book prints between scenes, and only the paragraph style brings a
/// break back. A break stays one whatever its glyph, and a paragraph that reads like it stays text.
#[test]
fn docx_scene_breaks_round_trip_with_any_glyph() {
    use quire_core::export::docx::export_docx;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{LiteraryNode, NodeId, Project, SourceWritingMode, Work};
    use quire_core::testkit::book_diff::assert_same_book;

    // 43 bytes as typed, which is too long for a scene break, and 35 once an importer has collapsed
    // the spaces.
    let spaced_out = ["\u{2766}"; 9].join("  ");
    let glyphs = [
        "* * *",
        &spaced_out,
        "\u{2766}",
        "\u{a7}",
        "~ \u{2767} ~",
        "\u{2022}",
        "1.",
        "Later",
        "A <&> B",
        "",
    ];
    for rtl in [false, true] {
        for glyph in glyphs {
            let line = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
            let mut blocks = vec![
                Block::SceneBreak,
                line("Before."),
                Block::SceneBreak,
                Block::SceneBreak,
            ];
            if !glyph.is_empty() {
                blocks.extend([line(glyph), Block::SceneBreak]);
            }
            blocks.push(line("After."));
            let mut work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Scenes".into(),
                    blocks,
                    children: Vec::new(),
                }],
                next_node_id: Some(2),
                ..Work::default()
            };
            work.metadata.title = "Glyphs".into();
            work.metadata.language = Some(if rtl { "ar" } else { "en" }.into());
            if rtl {
                work.source_page_direction = Some(PageDirection::Rtl);
                work.source_writing_mode = Some(SourceWritingMode::HorizontalRtl);
            }
            let mut project = Project::from_work(work.clone());
            project.volumes[0].layout.scene_break_glyph = glyph.into();
            let exported = export_docx(
                &project,
                &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
            )
            .expect("export docx");
            let reimported = DocxImporter.import(&exported.bytes).expect("reimport docx");
            assert_same_book(&work, &reimported);
        }
    }
}

/// A line of ornaments is a scene break only when that loses nothing. With a ruby or a note it stays
/// a paragraph, also in a file that marks it as a break or does not mark it as text.
#[test]
fn docx_ornaments_with_a_ruby_or_a_note_are_never_a_scene_break() {
    let flowers = ["\u{2766}"; 9].join("\u{a0}");
    let run = |props: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let note = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    for style in ["Normal", "QuireSceneBreak"] {
        for props in ["", "<w:b/>", "<w:b/><w:i/>"] {
            let styled = |inline: Inline| match props {
                "" => inline,
                "<w:b/>" => Inline::Strong(vec![inline]),
                _ => Inline::Strong(vec![Inline::Emphasis(vec![inline])]),
            };
            for line in ["\u{2766}", "* * *", &flowers] {
                let ruby = format!(
                    r#"<w:r><w:rPr>{props}</w:rPr><w:ruby><w:rt><w:r><w:t>flowers</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>{line}</w:t></w:r></w:rubyBase></w:ruby></w:r>"#
                );
                let noted = run(props, line) + note;
                let ruby_block = Block::paragraph(vec![styled(Inline::Ruby {
                    base: line.into(),
                    annotation: "flowers".into(),
                })]);
                let noted_block = Block::paragraph(vec![
                    styled(Inline::Text(line.into())),
                    Inline::Footnote(vec![Inline::Text("Kept.".into())]),
                ]);
                for (content, expected) in [
                    (run(props, line), Block::SceneBreak),
                    (ruby, ruby_block),
                    (noted, noted_block),
                ] {
                    let mut builder = DocxBuilder::new();
                    builder.set_styles(&format!(
                        r#"{}<w:style w:type="paragraph" w:styleId="QuireSceneBreak"><w:name w:val="Quire Scene Break"/></w:style>"#,
                        standard_styles_xml()
                    ));
                    builder.add_entry(
                        "word/footnotes.xml",
                        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:r><w:t>Kept.</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
                    );
                    builder.add_doc_rel("rNotes", TRANS_FOOTNOTES_REL, "footnotes.xml", false);
                    let docx = builder.build_with_body(&format!(
                        r#"<w:p><w:r><w:t>Before.</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{content}</w:p>"#
                    ));
                    let work = DocxImporter.import(&docx).expect("import docx");
                    assert_eq!(work.tree[0].blocks[1..], [expected], "{style} {content}");
                }
            }
        }
    }
}

/// A Prologue before the Heading 1 Parts and an Epilogue after them are matter, not chapters:
/// the book stays on the Parts and Chapters rule, and both stay at the top level beside the
/// Parts (the Epilogue never nests into the last Part).
#[test]
fn prologue_and_epilogue_around_parts_stay_top_level_matter() {
    let para = |style: Option<&str>, text: &str| match style {
        Some(s) => format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{s}"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        ),
        None => format!(r#"<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"#),
    };
    for opening in [None, Some("Prologue"), Some("Prologue: The Storm")] {
        for closing in [
            None,
            Some("Epilogue"),
            Some("Afterword"),
            Some("About the Author"),
        ] {
            let mut body = String::new();
            if let Some(title) = opening {
                body.push_str(&para(Some("Heading1"), title));
                body.push_str(&para(None, "Opening prose."));
            }
            for (part, chapters) in [
                ("Part I", &["Chapter 1", "Chapter 2"][..]),
                ("Part II", &["Chapter 3"]),
            ] {
                body.push_str(&para(Some("Heading1"), part));
                for ch in chapters {
                    body.push_str(&para(Some("Heading2"), ch));
                    body.push_str(&para(None, "Body."));
                }
            }
            if let Some(title) = closing {
                body.push_str(&para(Some("Heading1"), title));
                body.push_str(&para(None, "Closing prose."));
            }
            let mut builder = DocxBuilder::new();
            builder.set_styles(standard_styles_xml());
            let work = DocxImporter
                .import(&builder.build_with_body(&body))
                .expect("docx imports");
            let shape: Vec<(NodeKind, &str, Vec<&str>)> = work
                .tree
                .iter()
                .map(|n| {
                    let children = n.children.iter().map(|c| c.title.as_str()).collect();
                    (n.kind, n.title.as_str(), children)
                })
                .collect();
            let mut expected = Vec::new();
            if let Some(title) = opening {
                expected.push((NodeKind::FrontMatter, title, vec![]));
            }
            expected.push((NodeKind::Part, "Part I", vec!["Chapter 1", "Chapter 2"]));
            expected.push((NodeKind::Part, "Part II", vec!["Chapter 3"]));
            if let Some(title) = closing {
                expected.push((NodeKind::BackMatter, title, vec![]));
            }
            assert_eq!(shape, expected, "{opening:?} {closing:?}");
            assert!(
                work.structured_import_warnings.iter().any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::ImportStructureSummary {
                        split_rule: ImportSplitRule::DocxPartsAndChapters,
                        part_count: 2,
                        ..
                    })
                )),
                "{opening:?} {closing:?}: {:?}",
                work.structured_import_warnings
            );
        }
    }
}

#[test]
fn docx_code_paragraphs_preserve_tabs_and_align_trailing_spaces_with_markdown() {
    let mut builder = DocxBuilder::new();
    builder.set_styles(concat!(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="SourceCode"><w:name w:val="Source Code"/></w:style>"#,
    ));
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Code</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Prose</w:t><w:tab/><w:t>gap.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="SourceCode"/></w:pPr><w:r><w:tab/><w:t xml:space="preserve">indented   </w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="SourceCode"/></w:pPr><w:r><w:t>ab</w:t><w:tab/><w:t>cd  </w:t></w:r></w:p>"#,
    );
    let docx_work = DocxImporter
        .import(&builder.build_with_body(body))
        .expect("import docx with code tabs");
    assert_eq!(docx_work.tree[0].blocks[0].plain_text(), "Prose gap.");
    let Block::Preformatted {
        content: docx_code, ..
    } = &docx_work.tree[0].blocks[1]
    else {
        panic!(
            "expected preformatted block: {:?}",
            docx_work.tree[0].blocks
        );
    };
    let md_work = quire_core::importer::MarkdownImporter
        .import(b"# Code\n\n```\n\tindented   \nab\tcd  \n```\n")
        .expect("import markdown with code tabs");
    let Block::Preformatted {
        content: md_code, ..
    } = &md_work.tree[0].blocks[0]
    else {
        panic!("expected preformatted block in markdown");
    };
    assert_eq!(
        quire_core::model::plain_lines(docx_code),
        vec!["        indented   ", "ab      cd  "]
    );
    assert_eq!(
        quire_core::model::plain_lines(docx_code),
        quire_core::model::plain_lines(md_code),
        "DOCX and Markdown code lines must expand tabs and keep trailing spaces identically"
    );
}

#[test]
fn hand_authored_quire_chapter_without_outline_lvl_aligns_across_auto_and_explicit_policy() {
    let mut flat = DocxBuilder::new();
    flat.set_styles(
        r#"<w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/></w:style>"#,
    );
    let flat_bytes = flat.build_with_body(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="QuireChapter"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>First.</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="QuireChapter"/></w:pPr><w:r><w:t>Two</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Second.</w:t></w:r></w:p>"#,
    ));
    let auto_work = DocxImporter
        .import(&flat_bytes)
        .expect("auto flat quire docx");
    assert_eq!(
        auto_work
            .structure_decision
            .as_ref()
            .unwrap()
            .heading_counts[0],
        2,
        "flat QuireChapter without outlineLvl must count as H1"
    );
    let h1_work = DocxImporter
        .import_with_policy(&flat_bytes, StructurePolicy::H1Chapters)
        .expect("explicit H1Chapters flat quire docx");
    assert_eq!(h1_work.tree.len(), 2);
    assert_eq!(h1_work.tree[0].title, "One");
    assert_eq!(h1_work.tree[1].title, "Two");

    let mut two_tier = DocxBuilder::new();
    two_tier.set_styles(concat!(
        r#"<w:style w:type="paragraph" w:styleId="QuirePart"><w:name w:val="QuirePart"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style>"#,
    ));
    let two_tier_bytes = two_tier.build_with_body(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="QuirePart"/></w:pPr><w:r><w:t>Part I</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="QuireChapter"/></w:pPr><w:r><w:t>Chapter 1</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr><w:r><w:t>Sub</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Body.</w:t></w:r></w:p>"#,
    ));
    let nested = DocxImporter
        .import(&two_tier_bytes)
        .expect("two-tier quire docx");
    assert_eq!(
        nested.structure_decision.as_ref().unwrap().heading_counts[0],
        1
    );
    assert_eq!(
        nested.structure_decision.as_ref().unwrap().heading_counts[1],
        1
    );
    assert!(
        matches!(
            nested.tree[0].children[0].blocks.first(),
            Some(Block::Heading { level: 2, .. })
        ),
        "Heading 3 inside QuireChapter under QuirePart must map to level 2 subheading: {:?}",
        nested.tree[0].children[0].blocks
    );
}

#[test]
fn docx_preserves_the_original_and_alt_text_when_an_svg_contains_a_blocked_raster() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="data:image/gif;base64,R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw=="/></svg>"#;
    let mut builder = DocxBuilder::new();
    builder.add_entry("word/media/map.svg", svg.to_vec());
    builder.add_doc_rel("rMap", TRANS_IMAGE_REL, "media/map.svg", false);
    let work = DocxImporter
        .import(&builder.build_with_body(concat!(
            r#"<w:p><w:r><w:t>Territories</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" descr="Map"/><a:blip r:embed="rMap"/></wp:inline></w:drawing></w:r></w:p>"#,
        )))
        .unwrap();
    let id = AssetId("word/media/map.svg".into());
    let map = work.assets.get(&id).unwrap();
    assert_eq!(map.bytes, svg);
    assert!(map.cached_intrinsic_dims().is_err());
    assert!(work.tree[0].blocks.iter().any(|block| matches!(
        block, Block::Image { asset_id, alt, .. } if asset_id == &id && alt == "Map"
    )));
}

#[test]
fn docx_media_import_probes_headers_without_full_pixel_decode_and_reports_typed_structure_reason() {
    use quire_core::importer::ImportStructureReason;

    fn png_crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    // Header-only PNG (valid IHDR 4000x3000 + empty IDAT marker, no compressed pixel stream)
    // imports cleanly via header-only probing without full pixel decode.
    let mut ihdr = Vec::with_capacity(17);
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&4000u32.to_be_bytes());
    ihdr.extend_from_slice(&3000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut header_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    header_png.extend_from_slice(&13u32.to_be_bytes());
    header_png.extend_from_slice(&ihdr);
    header_png.extend_from_slice(&png_crc32(&ihdr).to_be_bytes());
    header_png.extend_from_slice(&0u32.to_be_bytes());
    header_png.extend_from_slice(b"IDAT");
    header_png.extend_from_slice(&png_crc32(b"IDAT").to_be_bytes());
    let mut builder = DocxBuilder::new();
    builder.set_styles(standard_styles_xml());
    builder.add_entry("word/media/plate.png", header_png);
    builder.add_doc_rel("rPlate", TRANS_IMAGE_REL, "media/plate.png", false);
    let work = DocxImporter
        .import(&builder.build_with_body(concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Art</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Plate"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rPlate"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        )))
        .expect("header-only png must pass fast header probe during DOCX import");
    assert!(
        work.assets
            .get(&AssetId("word/media/plate.png".into()))
            .is_some()
    );

    // Missing required OPC parts report ImportStructureReason::DocxStructure.
    let mut empty_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut empty_zip));
        zw.start_file("dummy.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zw, b"hi").unwrap();
        zw.finish().unwrap();
    }
    let err = DocxImporter
        .import(&empty_zip)
        .expect_err("missing [Content_Types].xml must fail");
    assert_eq!(
        err.structure_reason(),
        Some(ImportStructureReason::DocxStructure)
    );
    assert_eq!(
        err.reason(),
        Some(quire_core::error::ErrorReason::InvalidDocx)
    );
}

#[test]
fn docx_code_paragraph_matches_markdown_fenced_code_trailing_spaces_and_tabs() {
    use quire_core::importer::MarkdownImporter;

    let mut builder = DocxBuilder::new();
    builder.set_styles(concat!(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="SourceCode"><w:name w:val="Source Code"/></w:style>"#,
    ));
    let bytes = builder.build_with_body(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Code</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="SourceCode"/></w:pPr><w:r><w:t xml:space="preserve">  indent  </w:t><w:br/><w:tab/><w:t xml:space="preserve">tabbed   </w:t><w:br/><w:t>plain</w:t></w:r></w:p>"#,
    ));
    let docx_work = DocxImporter
        .import(&bytes)
        .expect("import docx code parity");
    let docx_lines = match &docx_work.tree[0].blocks[0] {
        Block::Preformatted { content, .. } => quire_core::model::plain_lines(content),
        other => panic!("expected Preformatted from DOCX, got {other:?}"),
    };

    let md = "# Code\n\n```\n  indent  \n\ttabbed   \nplain\n```\n";
    let md_work = MarkdownImporter
        .import(md.as_bytes())
        .expect("import markdown code parity");
    let md_lines = match &md_work.tree[0].blocks[0] {
        Block::Preformatted { content, .. } => quire_core::model::plain_lines(content),
        other => panic!("expected Preformatted from Markdown, got {other:?}"),
    };
    assert_eq!(docx_lines, md_lines);
}
