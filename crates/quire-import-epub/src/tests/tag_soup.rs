//! Seeded tag soup. The generator writes malformed chapters and records what must become of each
//! text token it writes. Each chapter is imported as a single chapter and as a book that the
//! table of contents splits on anchors, and the import must keep every promise.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use quire_core::testkit::{SeededRng, run_seeded};

use super::*;

/// What the imported book must do with one generated token.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fate {
    /// Body prose: exactly once, outside any footnote.
    Shown,
    /// Head, script, style or hidden content: never.
    Dropped,
    /// Text of note definition `n`: in place once when nothing references the note, else in a
    /// footnote and never in prose.
    InNote(usize),
}

struct Note {
    referenced: bool,
}

struct Soup {
    html: String,
    fates: Vec<Fate>,
    notes: Vec<Note>,
    containers: usize,
    anchors: usize,
}

/// Elements the soup opens and may leave unclosed, as start tag and name. Formatting carries
/// attributes, which its reopened copies stand for without holding them. Table and definition
/// list parts open only in their own parent.
const OPENABLE: &[(&str, &str)] = &[
    ("em", "em"),
    (
        r#"em class="c" dir="ltr" lang="en" title="t" data-x="1""#,
        "em",
    ),
    ("strong", "strong"),
    (
        r#"strong style="font-style:italic" class="s" data-x="1" data-y="2""#,
        "strong",
    ),
    (r#"a href="ch1.xhtml" class="l" data-x="1""#, "a"),
    (
        r#"b x="" x="" x="" x="" x="" x="" x="" x="" x="" x="" x="" x="" class="b" dir="ltr""#,
        "b",
    ),
    ("span", "span"),
    ("ruby", "ruby"),
    ("div", "div"),
    ("section", "section"),
    ("blockquote", "blockquote"),
    ("p", "p"),
    ("pre", "pre"),
    ("ul", "ul"),
    ("ol", "ol"),
    ("li", "li"),
    ("dl", "dl"),
    ("table", "table"),
    ("tbody", "tbody"),
    ("tr", "tr"),
    ("td", "td"),
    ("caption", "caption"),
    ("dt", "dt"),
    ("dd", "dd"),
];

/// Parts that open only inside their own parent.
const PARTS: &[&str] = &["tbody", "tr", "td", "caption", "dt", "dd"];

struct Writer<'r> {
    rng: &'r mut SeededRng,
    html: String,
    fates: Vec<Fate>,
    notes: Vec<Note>,
    containers: usize,
    anchors: usize,
    stack: Vec<&'static str>,
    refs_to_write: Vec<usize>,
    defs_to_write: Vec<usize>,
    /// Headings may be left open.
    open_headings: bool,
    /// Notes written inside another note left open, which therefore define nothing themselves.
    absorbed: Vec<bool>,
    /// Notes whose definition stands: a later element with the same id defines nothing.
    defined: Vec<usize>,
    /// The label token of each note's reference, once written.
    labels: Vec<Option<usize>>,
    /// Inside a hidden element left open: the start tags written in it, plus one for the hidden
    /// element itself. In pruned content every end tag closes the innermost open element
    /// whatever it names, so the hidden element ends when as many end tags have followed.
    hidden_depth: Option<usize>,
}

impl Writer<'_> {
    fn token(&mut self, fate: Fate) {
        let fate = if self.hidden_depth.is_some() {
            Fate::Dropped
        } else {
            fate
        };
        let n = self.fates.len();
        self.fates.push(fate);
        self.html.push_str(&format!(" T{n} "));
    }

    fn anchor(&mut self) {
        let n = self.anchors;
        self.anchors += 1;
        if self.rng.bool_pct(50) {
            self.html.push_str(&format!(r#"<a id="toc{n}"/>"#));
        } else {
            self.html.push_str(&format!(r#"<a id="toc{n}"></a>"#));
        }
    }

    fn open(&mut self) {
        let parent = self.stack.last().copied();
        let (start, name) = match parent {
            Some("table") if self.rng.bool_pct(70) => {
                let part = *self.rng.choose(&["tr", "caption", "tbody"]);
                (part, part)
            }
            Some("tbody") if self.rng.bool_pct(80) => ("tr", "tr"),
            Some("tr") if self.rng.bool_pct(80) => ("td", "td"),
            Some("dl") if self.rng.bool_pct(70) => {
                let part = *self.rng.choose(&["dt", "dd"]);
                (part, part)
            }
            _ => loop {
                let (start, name) = *self.rng.choose(OPENABLE);
                if !PARTS.contains(&name) {
                    break (start, name);
                }
            },
        };
        self.html.push_str(&format!("<{start}>"));
        self.stack.push(name);
        if let Some(depth) = self.hidden_depth.as_mut() {
            *depth += 1;
        }
    }

    fn end_tag(&mut self, tag: &str) {
        self.html.push_str(&format!("</{tag}>"));
        if let Some(depth) = self.hidden_depth {
            self.hidden_depth = depth.checked_sub(1).filter(|&d| d > 0);
        }
    }

    fn close(&mut self) {
        if let Some(tag) = self.stack.pop()
            && self.rng.bool_pct(70)
        {
            self.end_tag(tag);
        }
    }

    fn stray_end(&mut self) {
        let (_, name) = *self.rng.choose(OPENABLE);
        self.end_tag(name);
    }

    /// A heading, sometimes holding a note reference, in some soups sometimes left open, so
    /// the text after it joins it until a block ends it. A single-chapter book splits at `<h1>`
    /// and `<h2>` headings, so headings fall before, between and after its splits.
    fn heading(&mut self) {
        let open = self.open_headings && self.rng.bool_pct(25);
        let tag = *self.rng.choose(&["h1", "h2", "h3"]);
        self.html.push_str(&format!("<{tag}>"));
        if self.rng.bool_pct(30) {
            self.anchor();
        }
        self.token(Fate::Shown);
        if self.hidden_depth.is_none() && !self.refs_to_write.is_empty() && self.rng.bool_pct(40) {
            self.noteref();
        }
        if open {
            self.stack.push(tag);
        } else {
            self.html.push_str(&format!("</{tag}>"));
        }
    }

    /// Hidden content. A hidden `<div>` or `<span>` may be left open: everything written in it
    /// is dropped until end tags close it.
    fn hidden(&mut self) {
        let (open, close, name) = *self.rng.choose(&[
            (r#"<div hidden="hidden">"#, "</div>", "div"),
            (r#"<span style="display:none">"#, "</span>", "span"),
            ("<script>", "</script>", "script"),
        ]);
        self.html.push_str(open);
        self.token(Fate::Dropped);
        if name != "script" && self.hidden_depth.is_none() && self.rng.bool_pct(30) {
            self.hidden_depth = Some(1);
            self.stack.push(name);
        } else {
            self.html.push_str(close);
        }
    }

    /// Writes end tags until a hidden element left open has ended.
    fn end_hidden(&mut self) {
        while self.hidden_depth.is_some() {
            let name = self.stack.pop().unwrap_or("div");
            self.end_tag(name);
        }
    }

    /// A reference whose label is a token: hidden when the reference resolves, shown once when
    /// its note sits inside another and so has no definition of its own.
    fn noteref(&mut self) {
        let i = self.rng.range(self.refs_to_write.len());
        let note = self.refs_to_write.swap_remove(i);
        let label = self.fates.len();
        self.fates.push(if self.absorbed[note] {
            Fate::Shown
        } else {
            Fate::Dropped
        });
        self.labels[note] = Some(label);
        self.html.push_str(&format!(
            r##"<a epub:type="noteref" href="#n{note}"> T{label} </a>"##
        ));
    }

    /// A closed notes container. A paragraph, a ruby, or a `<div>` inside a definition may be
    /// left open, and so may a definition: the definitions after it in the container then sit
    /// inside it, and their text shares its fate. A definition written as a paragraph may leave
    /// out its `</p>` and still ends at the next definition, as sibling paragraphs do. After a
    /// definition may come another element with the id of a note already defined, which
    /// defines nothing and reads in place. `</section>` closes them all.
    fn notes_container(&mut self) {
        self.containers += 1;
        self.html.push_str(r#"<section epub:type="footnotes">"#);
        let count = 1 + self.rng.range(self.defs_to_write.len().min(3));
        let mut open_def = None;
        for _ in 0..count {
            let i = self.rng.range(self.defs_to_write.len());
            let note = self.defs_to_write.swap_remove(i);
            let owner = open_def.unwrap_or(note);
            if owner != note {
                self.absorbed[note] = true;
                if let Some(label) = self.labels[note] {
                    self.fates[label] = Fate::Shown;
                }
            }
            let paragraph = self.rng.bool_pct(30);
            if paragraph {
                self.html
                    .push_str(&format!(r#"<p id="n{note}" epub:type="footnote">"#));
            } else {
                self.html
                    .push_str(&format!(r#"<aside id="n{note}" epub:type="footnote"><p>"#));
            }
            if owner == note {
                self.defined.push(note);
            }
            if self.rng.bool_pct(30) {
                self.html.push_str("<ruby>");
                self.token(Fate::InNote(owner));
                self.html.push_str("<rt>r</rt>");
            }
            self.token(Fate::InNote(owner));
            if paragraph {
                if self.rng.bool_pct(50) {
                    self.html.push_str("</p>");
                }
                continue;
            }
            if self.rng.bool_pct(50) {
                self.html.push_str("</p>");
            }
            if self.rng.bool_pct(30) {
                self.html.push_str("<div>");
                self.token(Fate::InNote(owner));
            }
            if open_def.is_none() && self.rng.bool_pct(15) {
                open_def = Some(note);
            } else {
                self.html.push_str("</aside>");
            }
            if !self.defined.is_empty() && self.rng.bool_pct(25) {
                let repeated = *self.rng.choose(&self.defined);
                self.html.push_str(&format!(
                    r#"<aside id="n{repeated}" epub:type="footnote"><p>"#
                ));
                self.token(open_def.map_or(Fate::Shown, Fate::InNote));
                self.html.push_str("</p></aside>");
            }
        }
        self.html.push_str("</section>");
    }

    fn step(&mut self) {
        let hidden = self.hidden_depth.is_some();
        match self.rng.range(100) {
            0..=29 => self.token(Fate::Shown),
            30..=49 => self.open(),
            50..=64 => self.close(),
            65..=69 => self.stray_end(),
            // Inside hidden content nothing but text and elements: a note or an anchor there
            // would never be seen.
            _ if hidden => self.token(Fate::Shown),
            70..=76 => self.anchor(),
            77..=81 => self.heading(),
            82..=86 => self.hidden(),
            87..=93 if !self.refs_to_write.is_empty() => self.noteref(),
            94..=97 if !self.defs_to_write.is_empty() => self.notes_container(),
            98 => self
                .html
                .push_str("<head><style>p { margin: 0; }</style></head>"),
            _ => self.token(Fate::Shown),
        }
    }
}

fn generate(rng: &mut SeededRng, steps: usize) -> Soup {
    let note_count = rng.range(5);
    let notes: Vec<Note> = (0..note_count)
        .map(|_| Note {
            referenced: rng.bool_pct(70),
        })
        .collect();
    let refs_to_write = (0..note_count).filter(|&n| notes[n].referenced).collect();
    let head_shape = rng.range(4);
    let open_headings = rng.bool_pct(50);
    let mut w = Writer {
        rng,
        html: String::new(),
        fates: Vec::new(),
        notes,
        containers: 0,
        anchors: 0,
        stack: Vec::new(),
        refs_to_write,
        defs_to_write: (0..note_count).collect(),
        hidden_depth: None,
        open_headings,
        absorbed: vec![false; note_count],
        defined: Vec::new(),
        labels: vec![None; note_count],
    };
    w.html.push_str(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">"#,
    );
    // A head that closes, a head that `<body>` ends, a head that body content ends, or none.
    if head_shape < 3 {
        w.html.push_str("<head><title>Doc</title><script>");
        w.token(Fate::Dropped);
        w.html.push_str("</script>");
    }
    match head_shape {
        0 => w.html.push_str("</head><body>"),
        2 => {}
        _ => w.html.push_str("<body>"),
    }
    for _ in 0..steps {
        w.step();
    }
    w.end_hidden();
    // A chapter with no text at all is rejected as empty, which is not what this suite tests.
    if !w.fates.contains(&Fate::Shown) {
        w.token(Fate::Shown);
    }
    while !w.refs_to_write.is_empty() {
        w.noteref();
    }
    while !w.defs_to_write.is_empty() {
        w.notes_container();
    }
    if w.rng.bool_pct(50) {
        while !w.stack.is_empty() {
            w.close();
        }
    }
    if w.rng.bool_pct(70) {
        w.html.push_str("</body>");
    }
    w.html.push_str("</html>");
    // End tags with nothing left to close.
    for _ in 0..w.rng.range(3) {
        let (_, name) = *w.rng.choose(OPENABLE);
        w.html.push_str(&format!("</{name}>"));
    }
    Soup {
        html: w.html,
        fates: w.fates,
        notes: w.notes,
        containers: w.containers,
        anchors: w.anchors,
    }
}

const OPF_HEAD: &str = r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Soup</dc:title><dc:language>en</dc:language></metadata>"#;

fn import_single(html: &str) -> Work {
    let opf = format!(
        r#"{OPF_HEAD}<manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#
    );
    EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", html.as_bytes()),
        ]))
        .unwrap_or_else(|err| panic!("single chapter import failed: {err:?}\n{html}"))
}

fn import_split(html: &str, anchors: usize) -> Work {
    let opf = format!(
        r#"{OPF_HEAD}<manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="c1"/></spine></package>"#
    );
    let nav_points: String = std::iter::once(
        r#"<navPoint><navLabel><text>Start</text></navLabel><content src="ch1.xhtml"/></navPoint>"#
            .to_string(),
    )
    .chain((0..anchors).map(|n| {
        format!(
            r#"<navPoint><navLabel><text>Part {n}</text></navLabel><content src="ch1.xhtml#toc{n}"/></navPoint>"#
        )
    }))
    .collect();
    let ncx = format!("<ncx><navMap>{nav_points}</navMap></ncx>");
    EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/toc.ncx", ncx.as_bytes()),
            ("OEBPS/ch1.xhtml", html.as_bytes()),
        ]))
        .unwrap_or_else(|err| panic!("split book import failed: {err:?}\n{html}"))
}

/// Where each token landed: how often in prose and titles, and how often inside footnotes.
#[derive(Default)]
struct Landing {
    prose: BTreeMap<usize, usize>,
    in_notes: BTreeMap<usize, usize>,
    /// Paragraphs, headings, list items and table rows that hold no token.
    empty_units: Vec<String>,
    bad_levels: Vec<u8>,
}

fn tokens_in(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'T' {
            let digits = bytes[i + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 {
                found.push(text[i + 1..i + 1 + digits].parse().unwrap());
                i += 1 + digits;
                continue;
            }
        }
        i += 1;
    }
    found
}

impl Landing {
    fn of(work: &Work) -> Self {
        let mut landing = Self::default();
        let mut nodes: Vec<&LiteraryNode> = work.tree.iter().collect();
        while let Some(node) = nodes.pop() {
            landing.count(&node.title, false);
            for block in &node.blocks {
                landing.block(block);
            }
            nodes.extend(&node.children);
        }
        landing
    }

    fn count(&mut self, text: &str, in_note: bool) -> usize {
        let found = tokens_in(text);
        let map = if in_note {
            &mut self.in_notes
        } else {
            &mut self.prose
        };
        for &n in &found {
            *map.entry(n).or_default() += 1;
        }
        found.len()
    }

    fn inlines(&mut self, inlines: &[Inline], in_note: bool) -> usize {
        inlines
            .iter()
            .map(|inline| match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    self.count(s, in_note)
                }
                Inline::Ruby { base, annotation } => {
                    self.count(base, in_note) + self.count(annotation, in_note)
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    self.inlines(children, in_note)
                }
                Inline::Footnote(children) => self.inlines(children, true),
                Inline::LineBreak => 0,
            })
            .sum()
    }

    fn unit(&mut self, inlines: &[Inline]) {
        if self.inlines(inlines, false) == 0 {
            let mut text = String::new();
            inlines.iter().for_each(|i| i.plain_text(&mut text));
            self.empty_units.push(text);
        }
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Paragraph { content, .. } | Block::Preformatted { content, .. } => {
                self.unit(content)
            }
            Block::Heading { level, content, .. } => {
                // Body `<h1>` keeps level 1, as title pages in real books do. Exports clamp it.
                if !(1..=6).contains(level) {
                    self.bad_levels.push(*level);
                }
                self.unit(content);
            }
            Block::BlockQuote(blocks) => blocks.iter().for_each(|b| self.block(b)),
            Block::List { items, .. } => items.iter().for_each(|item| self.unit(item)),
            Block::Table { headers, rows } => {
                for row in std::iter::once(headers)
                    .filter(|h| !h.is_empty())
                    .chain(rows)
                {
                    let held: usize = row.iter().map(|cell| self.inlines(cell, false)).sum();
                    if held == 0 {
                        self.empty_units
                            .push(format!("table row of {} cells", row.len()));
                    }
                }
            }
            Block::SceneBreak | Block::Image { .. } => {}
        }
    }
}

fn check(soup: &Soup, work: &Work, how: &str) {
    let context = || format!("{how} import of\n{}", soup.html);
    work.validate()
        .unwrap_or_else(|err| panic!("invalid work ({err}) from {}", context()));
    let landing = Landing::of(work);
    assert!(
        landing.bad_levels.is_empty(),
        "heading levels {:?} outside 1..=6 in {}",
        landing.bad_levels,
        context()
    );
    assert!(
        landing.empty_units.is_empty(),
        "blocks without text {:?} in {}",
        landing.empty_units,
        context()
    );
    for (n, fate) in soup.fates.iter().enumerate() {
        let prose = landing.prose.get(&n).copied().unwrap_or(0);
        let in_notes = landing.in_notes.get(&n).copied().unwrap_or(0);
        let ok = match *fate {
            Fate::Shown => prose == 1 && in_notes == 0,
            Fate::Dropped => prose + in_notes == 0,
            Fate::InNote(note) => {
                if soup.notes[note].referenced {
                    prose == 0 && in_notes >= 1
                } else {
                    // An unreferenced note stays where it was written.
                    prose == 1 && in_notes == 0
                }
            }
        };
        assert!(
            ok,
            "T{n} ({fate:?}) landed {prose} times in prose and {in_notes} times in notes, {}",
            context()
        );
    }
}

#[test]
fn tag_soup_keeps_every_token_its_generator_promised() {
    run_seeded("epub_tag_soup", 300, |_seed, rng| {
        let steps = 4 + rng.range(24);
        let soup = generate(rng, steps);
        check(&soup, &import_single(&soup.html), "single chapter");
        // Without anchors the split book has one TOC entry for the whole file, the same import
        // as the single chapter.
        if soup.anchors > 0 {
            check(&soup, &import_split(&soup.html, soup.anchors), "split book");
        }
        assert!(soup.containers <= soup.notes.len());
    });
}

/// Import time of the generated chapter with `steps` steps, best of three runs.
fn best_import_time(steps: usize) -> Duration {
    let mut rng = SeededRng::new(0x5eed_50f7);
    let soup = generate(&mut rng, steps);
    (0..3)
        .map(|_| {
            let started = Instant::now();
            import_single(&soup.html);
            started.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn tag_soup_import_time_grows_linearly_with_the_chapter() {
    let base = best_import_time(2_000);
    let quadrupled = best_import_time(8_000);
    // Linear work takes about four times as long. Quadratic work would take sixteen.
    assert!(
        quadrupled < base * 10 + Duration::from_millis(20),
        "4x the soup took {quadrupled:?} against {base:?}"
    );
}

/// A spine file whose `<script>`, `<style>`, `<title>`, or `<noscript>` lacks its end tag loses
/// the text after it. The import keeps that loss as it is and reports it once per file, naming
/// the file, the element, and the words hidden. A file that loses nothing reports nothing.
#[test]
fn text_hidden_by_an_unclosed_raw_text_element_is_reported_per_file() {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Hidden</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="ch3.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/></spine></package>"#;
    let page = |head: &str, body: &str| {
        format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title>{head}</head><body>{body}</body></html>"#
        )
    };
    let ch1 = page(
        "",
        "<p>Kept</p>\n<script>var a = 1;\n<p>Lost words here</p>\n<p>And more</p>\n<script>b</script>",
    );
    let ch2 = page(
        "<style>p {}</style>",
        "<p>Nothing lost</p>\n<script>c</script>",
    );
    let ch3 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><noscript>Turn on scripts<link rel="x"/>
<body><p>Every word after it</p></body></html>"#;
    let work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ("OEBPS/ch2.xhtml", ch2.as_bytes()),
            ("OEBPS/ch3.xhtml", ch3.as_bytes()),
        ]))
        .expect("import keeps the files it can read");
    let hidden: Vec<_> = work
        .structured_import_warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(quire_core::diagnostics::WarningDetail::ImportTextHiddenByUnclosedTag {
                path,
                element,
                words,
            }) => {
                assert_eq!(w.code, quire_core::diagnostics::WarningCode::DroppedContent);
                Some((path.as_str(), element.as_str(), *words))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        hidden,
        [
            ("OEBPS/ch1.xhtml", "script", 5),
            ("OEBPS/ch3.xhtml", "noscript", 4)
        ]
    );
    let text: String = work
        .tree
        .iter()
        .flat_map(|n| block_texts(&n.blocks))
        .collect();
    assert!(
        text.contains("Kept") && text.contains("Nothing lost"),
        "{text}"
    );
    assert!(
        !text.contains("Lost words") && !text.contains("Every word"),
        "{text}"
    );
}
