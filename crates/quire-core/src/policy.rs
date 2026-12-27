//! Shared safety limits and calibrated thresholds for the core, importers, and adapters.
//!
//! Cross-crate resource bounds and shared bindery warning thresholds are declared once here
//! with calibration notes (leaving module-local algorithm or layout tuning constants beside
//! their single consumer). Tighten or widen only with measured corpus evidence.

/// Maximum characters allowed in a work or volume title.
///
/// Importers truncate longer source titles with `…` via [`truncate_title`]; explicit structure
/// edits (the `structure` module) reject titles above this length.
///
/// Calibration: estimated long real titles with subtitles stay under ~250 characters; 500 keeps
/// ~2x headroom while bounding title-page and running-header layout cost.
pub const MAX_TITLE_CHARS: usize = 500;

/// Maximum literary nodes (sections and chapters) in one book, whether an import creates them or
/// a chapter split does.
///
/// Calibration: the largest real serials reach about 3,000 chapters plus a few hundred parts and
/// matter sections. 20,000 keeps over six times that while bounding tree walks, structure
/// reports, and the undo scope of a whole-book edit.
pub const MAX_IMPORT_NODES: usize = 20_000;

/// Maximum split points accepted at once and chapter-break candidates listed in one report.
/// A report past it lists the first candidates in reading order, says `truncated`, and still
/// counts every match.
///
/// Calibration: a single-file serial holds at most about 3,000 chapter headings, the book size
/// the 3,000-chapter scaling target covers. 5,000 keeps two thirds more while bounding one report
/// at about 2 MiB of JSON and one split at one undo record of 5,000 boundaries.
pub const MAX_SPLIT_CANDIDATES: usize = 5_000;

/// Characters a chapter-break `StartsWith` prefix or `Regex` pattern may hold.
///
/// Calibration: chapter patterns people write (`^(Chapter|CHAPTER) [0-9IVXLC]+$`, a localized
/// list of section words) stay under 80 characters. 256 keeps three times that while bounding
/// what the regex compiler parses.
pub const MAX_SPLIT_PATTERN_CHARS: usize = 256;

/// Heap the regex compiler may use for one typed pattern, a chapter-break rule or a search; a
/// larger program is refused.
///
/// Calibration: the size follows the Unicode classes in a pattern, about 50 KB for each `\w`. Of 21
/// everyday searches the largest are `\w{3,20}` at 1,000 KB and five words caught in five groups at
/// 253 KB. 1 MiB keeps both while refusing repetition bombs such as `(\w{1,100}){1,100}` (over
/// 256 MiB) before they reach Browser WASM memory.
pub const MAX_REGEX_COMPILED_BYTES: usize = 1024 * 1024;

/// Heap the lazy DFA may cache while one typed pattern runs. Past it the matcher falls back to a
/// slower search with the same linear-time bound, never to an error.
///
/// Calibration: over 1.5 MB of prose in 600-character paragraphs, `\w{3,20}` takes 11 ms with a
/// 1 MiB cache, the same as with 2 MiB, and 123 ms with 256 KiB.
pub const MAX_REGEX_DFA_BYTES: usize = 1024 * 1024;

/// Bytes of inline markup one block may hold after an edit. An imported block past it stays editable
/// while it does not grow. What the matches of a replacement become is counted in the same bytes
/// before any of it is built.
///
/// Calibration: prose takes about 6 bytes a word, so 512 KiB is a paragraph of 85,000 words, a whole
/// novel. Every stretch of text a replacement puts back or types takes at least one of those bytes,
/// so an edit works with at most 524,288 of them, about 30 MB of memory.
pub const MAX_MARKUP_BYTES: usize = 512 * 1024;

/// Changes that one find-and-replace or smart-typography report lists, over all its samples. Past
/// it a page ends early, or lists the first changes of a single dense block. Counts stay exact, and
/// an edit still makes every change.
///
/// Calibration: a pattern such as `.` changes every character, and 20,000 list a paragraph of 3,500
/// words whole. A change takes 120 bytes of JSON in plain prose and 400 across ruby and emphasis,
/// so a full report is 2 to 8 MB.
pub const MAX_PREVIEW_CHANGES: usize = 20_000;

/// JSON bytes one such report may take, the counts of every chapter included. Browser WASM hands a
/// report over as one string.
///
/// Calibration: a change repeats its text in the segment, its runs and both sides of the sample.
/// One that takes in a whole formatted block has 6 bytes of JSON for each byte of markup, about
/// 3 MiB for the largest block (`MAX_MARKUP_BYTES`). 8 MiB lists two of those beside the counts of
/// 5,000 chapters.
pub const MAX_PREVIEW_BYTES: usize = 8 * 1024 * 1024;

/// JSON bytes of a chapter title that such a report repeats beside the counts of that chapter. A
/// longer one ends in `…` there.
///
/// Calibration: 200 bytes hold 200 Latin letters or 66 Chinese characters, and real chapter titles
/// stay under 80 characters. With them the counts of `MAX_IMPORT_NODES` chapters take at most 7.2 MB,
/// which leaves the samples of a report over 1 MiB. A project file can hold more chapters than that,
/// and a report that counts so many cuts their titles shorter still.
pub const MAX_COUNTED_TITLE_BYTES: usize = 200;

/// Longest block text, in characters, that chapter-break rules read as a possible title unless a
/// request sets `max_chars`. Longer blocks are prose and are skipped without allocating.
///
/// Calibration: chapter headings in the 82-book EPUB corpus stay under 80 characters with their
/// subtitles. 120 leaves room for long subtitles while still skipping almost every paragraph of
/// narrative prose. A request may raise it to `MAX_TITLE_CHARS`.
pub const DEFAULT_SPLIT_MAX_CHARS: usize = 120;

/// Words above which a book with a single body chapter is reported as worth splitting
/// (`single_chapter_split_hint`). This is an advisory threshold, not a resource bound.
///
/// Calibration: a short story runs under 7,500 words and is fine as one chapter. A text past
/// 8,000 words is a novelette or longer, which real books divide into chapters.
pub const SINGLE_CHAPTER_SPLIT_HINT_MIN_WORDS: usize = 8_000;

/// Maximum table columns kept per imported table; wider rows are truncated with a warning.
///
/// Calibration: book tables rarely pass 12 columns and wide reference tables reach about 30.
/// 64 keeps twice that while bounding per-row cell allocation.
pub const MAX_TABLE_COLUMNS: usize = 64;

/// Maximum footnote or endnote definitions kept from one source part.
///
/// Calibration: heavily annotated scholarly editions carry about 3,000 notes. 10,000 keeps
/// three times that while bounding note-map memory.
pub const MAX_FOOTNOTE_DEFS: usize = 10_000;

/// Text bytes of the longest EPUB block that reads as a note on the evidence of its class or its
/// links alone, without EPUB 3 note markup.
///
/// Calibration: a long scholarly footnote runs to about 600 words, 4 KB. 16 KB keeps four times
/// that, and is shorter than most chapters, so a chapter in a badly labelled wrapper stays one.
pub const MAX_INFERRED_NOTE_BYTES: usize = 16 * 1024;

/// Heap bytes that EPUB import keeps to resolve note references between files: the documents built
/// before their turn in the reading order, the notes of every file read so far, and what the
/// references did with them. Each is measured before it is kept. Notes take the place of documents,
/// which are built again at their turn; notes that still do not fit are not kept, and references to
/// them from other files stay text. Only the names of the files read are kept past the limit.
///
/// Calibration: across the XHTML files of the differential corpus (13 books, 20 MiB), a built
/// tree takes 1.45 times the bytes of its source, and at most 2.5 times for a file over 20 KB.
/// 32 MiB keeps about 16 MiB of source text, and at least 12 MiB at the worst ratio.
pub const MAX_CACHED_NOTE_DOM_BYTES: usize = 32 * 1024 * 1024;

/// EPUB 3 navigation group labels (a typed `<li><span>` without a link) kept as contents
/// entries. Labels past it are left out, their children hang under the enclosing entry, and the
/// structure decision counts them.
///
/// Calibration: no book of the 82-book EPUB corpus has a typed group label; a real book labels
/// at most a few dozen parts or volumes. 4,096 keeps two orders of magnitude over that while
/// bounding label memory at 2 MiB of titles.
pub const MAX_TOC_GROUP_LABELS: usize = 4_096;

/// Containers (parts, volumes, books) the EPUB contents list may open. Entries past it become
/// plain nodes, and the structure decision counts them.
///
/// Calibration: the corpus maximum is 7 parts in one book; long serials grouped by arc reach a
/// few hundred. 4,096 keeps over ten times that while bounding the container table.
pub const MAX_TOC_CONTAINERS: usize = 4_096;

/// Deepest container nesting the EPUB contents list may build (a volume holding books holding
/// parts is 3). Deeper entries become plain nodes, and the structure decision counts them.
///
/// Calibration: the corpus nests containers one level deep at most; an omnibus of volumes,
/// books, and parts nests three. 8 keeps more than twice that while bounding the open-container
/// stack the tree builder keeps per node.
pub const MAX_CONTAINER_DEPTH: usize = 8;

/// Formatting elements (`em`, `strong`, a link, ...) with the same name that an EPUB XHTML
/// tree remembers to reopen after a block boundary closes them.
///
/// Calibration: this is HTML's own limit for identical entries in its list of active
/// formatting elements, so trees match what a browser builds. It keeps the list, and the scan
/// each reopen makes of it, within a few entries per formatting name.
pub const MAX_REOPENED_FORMATTING_PER_NAME: usize = 3;

/// Maximum element nesting depth tracked in XML, XHTML, and HTML sources.
///
/// Depending on the format, deeper nesting is either rejected (DOCX / standalone HTML validation)
/// or degraded through overflow depth counters without growing ancestor stacks (EPUB XHTML).
///
/// Calibration: estimated real EPUB, HTML, and OOXML parts nest well below 40 levels; 256 keeps
/// >6x headroom while bounding stack and ancestor-tracking memory.
pub const MAX_NESTING_DEPTH: usize = 256;

/// Maximum PDF dictionaries visited per inherited page attribute, including the leaf.
/// The subset copier needs the same ancestors. A deeper tree can still supply all keys locally.
///
/// Calibration: 16,073 pages in 1,906 PDFs needed at most 2 levels. 256 leaves 128x
/// headroom while bounding each ancestor walk and its cycle detector.
pub(crate) const PAGE_TREE_DEPTH: usize = 256;

/// Renumber a working PDF before adding objects once its highest ID reaches
/// this value. This bounds sparse cross-reference output without rejecting files.
///
/// Calibration: the highest object ID across 1,906 source PDFs was 141. The
/// existing threshold leaves over 7,000x headroom for large and incremental PDFs.
pub(crate) const PDF_RENUMBER_AT_ID: u32 = 1_000_000;

/// Total decoded bytes when joining a PDF page's content streams into one form.
/// Each filter must fit the remaining budget. Charge completed streams at their
/// final size and failed streams at the largest decoded output observed before failure.
///
/// Calibration: the same corpus peaked at 26,568 decoded bytes per page (single streams).
/// 16 MiB leaves over 600x headroom for multi-stream pages while bounding expansion on WASM.
pub(crate) const MAX_PAGE_CONTENT_DECOMPRESS_BYTES: usize = 16 * 1024 * 1024;

/// Share one source PDF's byte allowance across distinct pass-through Flate members,
/// independent of preview order or selection. This bounds optional verification only.
/// Hitting it leaves the payload unverified and never changes or rejects the export.
///
/// Calibration: 512 distinct streams get 256 KiB each, over 9x the corpus peak of
/// 26,568 bytes. Repeated references and blank pages consume no additional share.
pub(crate) fn preserved_flate_budget(members: usize) -> usize {
    MAX_PAGE_CONTENT_DECOMPRESS_BYTES.min(crate::model::MAX_SOURCE_PDF_BYTES / members.max(1))
}

/// Nested SVG documents loaded through image data URLs, excluding the outer document.
/// The bundled book and proof fixtures use none. Eight levels allow repeated artwork
/// wrappers while bounding the recursive SVG parser stack on WASM.
pub const MAX_EMBEDDED_SVG_DEPTH: usize = 8;

/// Entries retained for stale library approvals and per-digest crash decisions.
/// Calibration: the existing native budget of 4,096 covers eight full
/// font ZIPs (MAX_FONT_ZIP_ENTRIES). A digest, a revision and a decision fit in about 100 JSON bytes.
pub const MAX_ASSET_HISTORY_ENTRIES: usize = 4096;

/// Maximum length of a sanitized file name or stem written to disk or into an archive.
///
/// Calibration: real book and font file names stay under 60 characters. 80 leaves room for a
/// suffix and stays far below the 255-byte file name limit on every supported OS.
pub const MAX_SAFE_FILENAME_LEN: usize = 80;

/// Per-entry decompressed byte limit for archive entries (`.quire`, EPUB, DOCX, ZIP imports).
///
/// Calibration: the largest single image or font in real books is about 20 MiB. 64 MiB keeps
/// three times that while bounding one decompression allocation.
pub const MAX_ARCHIVE_ENTRY_BYTES: usize = 64 * 1024 * 1024;

/// Total decompressed byte budget across one archive.
///
/// Calibration: heavily illustrated EPUBs reach about 100 MiB decompressed. 256 MiB keeps over
/// twice that and stays within browser WASM memory.
pub const MAX_ARCHIVE_TOTAL_BYTES: usize = 256 * 1024 * 1024;

/// Maximum source PDF size accepted on 64-bit native hosts (2 GiB).
///
/// Calibration: scanned print-ready monographs and illustrated books reach 500 MiB–1.5 GiB.
/// Zero-clone `PdfOverlay` imposition and streaming file I/O let 64-bit native hosts impose up to
/// 2 GiB cleanly while 32-bit Browser WASM remains capped at `MAX_SOURCE_PDF_BYTES` (128 MiB).
pub const NATIVE_MAX_SOURCE_PDF_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Maximum aggregate archive / illustrated manuscript byte budget on 64-bit native hosts
/// (`2,112 MiB` = `2 GiB` source/media ceiling + `64 MiB` `project.json` manifest headroom).
///
/// Calibration: text/XML content remains capped at `MAX_IMPORT_TEXT_BYTES` (48 MiB) and
/// `project.json` manifests at `MAX_ARCHIVE_ENTRY_BYTES` (64 MiB); adding 64 MiB above
/// `NATIVE_MAX_SOURCE_PDF_BYTES` ensures a 2 GiB source PDF can always save its `.quire`
/// archive with a nonempty manifest, well within `FileStore`'s 2,144 MiB single-artifact limit.
/// Browser WASM remains capped at `MAX_ARCHIVE_TOTAL_BYTES` (256 MiB).
pub const NATIVE_MAX_ARCHIVE_TOTAL_BYTES: u64 =
    2 * 1024 * 1024 * 1024 + MAX_ARCHIVE_ENTRY_BYTES as u64;

/// Maximum single binary media asset entry accepted on 64-bit native hosts (256 MiB).
///
/// Calibration: high-resolution uncompressed plates or color-separated scans in native art books
/// can exceed the 64 MiB WASM entry cap; 256 MiB keeps 4x headroom on 64-bit native hosts.
pub const NATIVE_MAX_MEDIA_ENTRY_BYTES: u64 = 256 * 1024 * 1024;

/// Active runtime maximum source PDF byte size (`2 GiB` on 64-bit native, `128 MiB` on WASM/32-bit).
#[inline]
pub const fn runtime_max_source_pdf_bytes() -> usize {
    #[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
    {
        NATIVE_MAX_SOURCE_PDF_BYTES as usize
    }
    #[cfg(not(all(not(target_arch = "wasm32"), target_pointer_width = "64")))]
    {
        crate::model::MAX_SOURCE_PDF_BYTES
    }
}

/// Active runtime aggregate archive/import byte ceiling (`2,112 MiB` on 64-bit native,
/// `256 MiB` on WASM/32-bit).
#[inline]
pub const fn runtime_max_archive_total_bytes() -> usize {
    #[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
    {
        NATIVE_MAX_ARCHIVE_TOTAL_BYTES as usize
    }
    #[cfg(not(all(not(target_arch = "wasm32"), target_pointer_width = "64")))]
    {
        MAX_ARCHIVE_TOTAL_BYTES
    }
}

/// Raw ZIP framing overhead (local headers, central directory, ZIP64 extras, and percent-encoded
/// asset keys) allowed above the aggregate decompressed payload cap when validating `.quire`
/// project archive container sizes.
///
/// Calibration: non-ASCII asset keys percent-encode up to 3x in `encode_asset_key` and are stored
/// in both the local header and central directory. 4,000 illustrated entries with 250-char
/// non-ASCII filenames add ~7-18 MiB of ZIP framing; 32 MiB gives comfortable headroom for large
/// multi-thousand-image books while `export_project_archive_to_writer_with_limit` enforces this
/// exact container ceiling so Quire never exports an archive it refuses to reopen.
pub const ARCHIVE_CONTAINER_OVERHEAD_BYTES: usize = 32 * 1024 * 1024;

/// Active runtime maximum raw `.quire` project container size accepted before ZIP extraction
/// (`runtime_max_archive_total_bytes() + ARCHIVE_CONTAINER_OVERHEAD_BYTES`).
#[inline]
pub const fn runtime_max_archive_container_bytes() -> usize {
    runtime_max_archive_total_bytes().saturating_add(ARCHIVE_CONTAINER_OVERHEAD_BYTES)
}

/// Active runtime per-entry binary media ceiling (`256 MiB` on 64-bit native, `64 MiB` on
/// WASM/32-bit). JSON manifests remain capped at `MAX_ARCHIVE_ENTRY_BYTES` (64 MiB) everywhere.
#[inline]
pub const fn runtime_max_media_entry_bytes() -> usize {
    #[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
    {
        NATIVE_MAX_MEDIA_ENTRY_BYTES as usize
    }
    #[cfg(not(all(not(target_arch = "wasm32"), target_pointer_width = "64")))]
    {
        MAX_ARCHIVE_ENTRY_BYTES
    }
}

/// Maximum central-directory entries accepted in a manuscript or project ZIP archive
/// (`.quire`, EPUB, DOCX, Markdown bundles).
///
/// Calibration: large 3,000-chapter serial EPUBs with assets hold ~3,500–5,000 ZIP entries;
/// 20,000 keeps 4x headroom while bounding central-directory scans against ZIP entry bombs.
pub const MAX_IMPORT_ZIP_ENTRIES: usize = 20_000;

/// Maximum relationships of one part in a `.docx` package. An export with more is refused, because
/// an import reads no further and would report the pictures past the limit as missing.
///
/// Calibration: each distinct picture, header and footer takes one, and the large serials that
/// `MAX_IMPORT_ZIP_ENTRIES` is measured on hold up to about 5,000 files in all. 16,384 keeps 3x
/// headroom while bounding the map that an import builds from a hostile file.
pub const MAX_DOCX_RELATIONSHIPS: usize = 16_384;

/// Maximum central-directory entries inspected in an illustration batch-replacement ZIP.
///
/// Calibration: bulk illustration batches accept at most 500 image files (`MAX_BATCH_FILES`),
/// plus OS metadata entries (`__MACOSX/`, `._*`); 4,096 keeps >8x headroom while capping
/// directory iteration on untrusted uploads.
pub const MAX_BATCH_ZIP_ENTRIES: usize = 4_096;

/// Maximum central-directory entries inspected in a font-pack ZIP (such as Google Fonts bundles).
///
/// Calibration: large super-family ZIP downloads contain 20–60 static/variable font files plus
/// license and metadata files; 512 keeps >8x headroom while bounding archive inspection.
pub const MAX_FONT_ZIP_ENTRIES: usize = 512;

/// Maximum UTF-8 byte length accepted for a `.quire-preset.json` craft recipe payload.
///
/// Calibration: a full preset including 256 woodcut drop-cap asset references serializes under
/// ~32 KiB; 256 KiB keeps 8x headroom while bounding JSON parser memory.
pub const MAX_PRESET_JSON_BYTES: usize = 256 * 1024;

/// Maximum undo (and redo) snapshots retained in a live session.
///
/// Calibration: combined with byte caps on retained undo assets and cloned chapter text, 30
/// steps cover typical iterative proofing sessions while bounding Browser WASM heap usage.
pub const MAX_UNDO_DEPTH: usize = 30;

/// Estimated spine thickness (mm) above which sewn-signature diagnostics recommend splitting
/// into multiple physical volumes. This is a bindery advisory threshold, not a resource bound.
///
/// Calibration: home-sewn signatures become unwieldy to round, back, and open flat past
/// ~35–40 mm; 40.0 mm flags overly thick single-volume splits consistently across diagnostics
/// and split previews.
pub const SPINE_THICKNESS_WARNING_MM: f64 = 40.0;

/// Narrowest text block, in body ems, before a compile warns that the column is narrow.
///
/// Calibration: book faces set about 2 letters per em, so 15 em holds about 30 letters a line.
/// Justified lines below about 30 letters open wide word gaps, and Bringhurst puts a comfortable
/// measure at 45 to 75 characters. A new book's Octavo page on A4 sets about 16 em and its
/// Sextodecimo page about 12 em, so the warning starts at the smallest fold.
pub const NARROW_MEASURE_MIN_EM: f64 = 15.0;

/// About how many letters of a book face one body em holds, to name a measure in letters a line.
///
/// Calibration: the average lowercase letter of a book face with its word space is about half
/// an em wide, the rule of thumb behind `NARROW_MEASURE_MIN_EM`.
pub const LETTERS_PER_EM: f64 = 2.0;

/// Maximum number of faces permitted inside a single TrueType / OpenType Collection (`.ttc`).
///
/// Calibration: CJK Super OTC bundles (such as Noto Serif/Sans CJK) contain up to 40 faces;
/// 64 keeps >1.5x headroom while rejecting `numFonts` header bombs before face iteration.
pub const MAX_TTC_FACES: usize = 64;

/// Maximum weighted paint operations allowed for a single COLR v1 base glyph.
///
/// Calibration: the admission DAG metric charges paint edges, gradient color stops, and a 2x
/// fallback factor for nested `PaintGlyph` clips. A synthetic emoji-scale fixture modeled on
/// Google `Noto Color Emoji` (4,012 base glyphs; heaviest glyph ~6,688 raw visits / ~7,800
/// weighted operations including gradient stops) stays under a quarter of `32,768`, leaving
/// generous headroom while rejecting exponential DAG fan-out in linear time.
pub const MAX_COLR_GLYPH_PAINTS: usize = 32_768;

/// Maximum weighted paint operations allowed across all color glyphs in one font face.
///
/// Calibration: under the same edge + stop + fallback metric, the 4,012-glyph emoji-scale
/// fixture totals ~360k weighted operations; `2,000,000` keeps >5x headroom over that synthetic
/// benchmark while bounding whole-font admission and PDF rendering work.
pub const MAX_COLR_TOTAL_PAINTS: usize = 2_000_000;

/// Maximum uncorroborated candidate review rows serialized in one Replace Source dry-run report.
///
/// Calibration: this is a UI/MCP report display cap rather than an import rejection bound; rows
/// beyond `200` remain conservatively `Drop` and are counted in `review_rows_omitted`. Across the
/// fixture and property-test corpus, revisions emit at most ~10 review rows; `200` keeps >10x
/// headroom for realistic revisions while bounding serialized dry-run payload size.
pub const MAX_REPLACE_REVIEW_ROWS: usize = 200;

/// Maximum node ids one undo or redo step lists in its reported `HistoryScope`; a wider step
/// reports the whole book instead.
///
/// Calibration: a merge, split, or find-and-replace in a real book touches under 100 chapters.
/// 256 keeps 2.5x headroom while capping the list that rides on every structure report at a few
/// KiB even for 3,000-chapter appends; the whole-book fallback only widens which drafts a step
/// invalidates.
pub const MAX_HISTORY_SCOPE_NODES: usize = 256;

/// Maximum characters kept from a code block's language hint (a Markdown fence info string or an
/// EPUB `language-x` class); a longer hint is dropped.
///
/// Calibration: real language tags stay under 20 characters (`objective-c`, `docker-compose`).
/// 64 keeps three times that while bounding a value that is only carried for round trips.
pub const MAX_CODE_LANGUAGE_CHARS: usize = 64;

/// Median display width, in columns, at or under which a line-broken paragraph is set line by
/// line as verse (no justification, no hyphenation, hanging turnovers). This is a typesetting
/// threshold, not a resource bound; East Asian wide characters count two columns.
///
/// Calibration (72-EPUB corpus plus a pandoc Tempest): verse and epigraph lines have a median of
/// at most about 58 columns (Tempest pentameter about 45, Gitanjali 21, Hong Lou Meng poems up to
/// 58 at two columns per wide character); line-broken prose sits well above (One Thousand and One
/// Nights 1,938, web-novel author notes 226 to 244).
pub const VERSE_MAX_MEDIAN_LINE_COLUMNS: usize = 60;

/// Maximum raw `.aff` file size accepted for a Hunspell spellcheck dictionary.
///
/// Calibration: VERO `pt-BR` `.aff` is ~800 KiB and LibreOffice Hungarian `.aff` is ~650 KiB;
/// 8 MiB keeps ~10x headroom while bounding affix-table parsing in Browser WASM.
pub const MAX_DICTIONARY_AFF_BYTES: usize = 8 * 1024 * 1024;

/// Maximum raw `.dic` file size accepted for a Hunspell spellcheck dictionary.
///
/// Calibration: VERO `pt-BR` `.dic` is 5.3 MiB, LibreOffice `de_DE_frami` is 4.2 MiB, and
/// Hungarian is 3.5 MiB; 16 MiB keeps ~3x headroom while bounding dictionary memory in WASM.
pub const MAX_DICTIONARY_DIC_BYTES: usize = 16 * 1024 * 1024;

/// Maximum compressed `.oxt` or `.zip` dictionary archive accepted on upload.
///
/// Calibration: large compressed Hunspell packs (VERO `pt-BR`, LibreOffice multi-variant English
/// `.oxt`) stay under ~3 MiB; 16 MiB gives >5x headroom while bounding upload memory.
pub const MAX_DICTIONARY_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum entries inspected inside a `.oxt` or `.zip` dictionary archive.
///
/// Calibration: LibreOffice `.oxt` extensions hold ~5–40 files; 256 prevents archive bombs.
pub const MAX_DICTIONARY_ARCHIVE_ENTRIES: usize = 256;

/// Maximum license/README text kept alongside an installed dictionary for attribution.
pub const MAX_DICTIONARY_LICENSE_BYTES: usize = 32 * 1024;

/// Maximum UTF-8 byte length of a dictionary display name.
pub const MAX_DICTIONARY_NAME_BYTES: usize = 128;

/// Maximum UTF-8 byte length of a dictionary source tag (e.g. `"starter"`, `"custom"`).
pub const MAX_DICTIONARY_SOURCE_BYTES: usize = 64;

/// Maximum serialized `meta.json` size for one stored dictionary.
///
/// Calibration: license text is capped at 32 KiB plus small metadata fields; 64 KiB leaves ~2x
/// headroom for JSON escaping while bounding metadata reads on disk and in browser storage.
pub const MAX_DICTIONARY_META_BYTES: usize = 64 * 1024;

/// Maximum expanded flag slots across all entries in a Hunspell `.dic` (after resolving `AF`
/// aliases) before handing input to `spellbook`.
///
/// Calibration: VERO `pt-BR` expands to ~1.2M flag slots and LibreOffice Hungarian to ~2.5M;
/// 16M `u16` flag slots (~32 MiB) keeps >6x headroom while blocking multi-gigabyte `AF` bombs.
pub const MAX_DICTIONARY_EXPANDED_FLAGS: usize = 16_000_000;

/// Maximum cumulative upstream whitespace-lookahead byte checks allowed across a `.dic` file
/// before handing input to `spellbook`.
///
/// Calibration: `spellbook` scans forward to the next non-whitespace byte after every ASCII space
/// inside a multi-word `.dic` entry; real starter dictionaries peak at 80-byte lines and single
/// word spaces (under ~200 KiB of lookahead across 300k entries). Capping worst-case lookahead at
/// 16 MiB keeps >80x headroom for legitimate multi-word dictionaries while rejecting quadratic
/// internal-whitespace runs in strictly O(N) time before `spellbook` runs.
pub const MAX_DICTIONARY_WHITESPACE_SCAN_BYTES: usize = 16 * 1024 * 1024;

/// Maximum UTF-8 byte length kept for one Review Words token/URL lookup key.
///
/// Calibration: real book words and printable URLs stay well under 256 bytes; capping long URLs
/// keeps occurrence lookup payloads bounded and representable over both WASM and HTTP.
pub const MAX_WORD_REVIEW_TOKEN_BYTES: usize = 256;

/// Maximum book-specific accepted spellings persisted in a `.quire` archive.
///
/// Calibration: long fantasy series glossaries reach a few hundred distinct names and coinages;
/// 10,000 keeps >20x headroom while bounding `project.json` size.
pub const MAX_ACCEPTED_WORDS: usize = 10_000;

/// Maximum UTF-8 bytes of one accepted spelling entry.
pub const MAX_ACCEPTED_WORD_BYTES: usize = 128;

/// Maximum Unicode character length accepted for a Review Words or Allowed-words filter query.
///
/// Calibration: matches `MAX_FIND_REPLACE_CHARS` (4,096 chars, at most 16 KiB UTF-8), which is
/// 16x `MAX_WORD_REVIEW_TOKEN_BYTES` and 32x below Native HTTP's 512 KiB JSON body limit so both
/// Native and WASM runtimes accept and reject filter queries identically.
pub const MAX_WORD_FILTER_CHARS: usize = 4_096;

/// Maximum grouped word entries returned in one paginated Review Words response.
pub const MAX_WORD_REVIEW_GROUPS_PAGE: usize = 200;

/// Maximum occurrence snippets returned in one paginated word-occurrences response.
pub const MAX_WORD_OCCURRENCES_PAGE: usize = 100;

/// Additional search matches that can be excluded from a single Review Words edit. The
/// 1,432-chapter corpus novel needed two for a 100-hit group. At most 2,048 addresses
/// (under 96 JSON bytes each) leave room for scope and text in a 512 KiB native request.
/// Beyond this the verified individual edits remain available.
pub const MAX_REVIEW_REPLACEMENT_SKIPS: usize = 2_048;

/// Truncates `title` to `MAX_TITLE_CHARS` characters, ending in `…`.
///
/// Returns the truncated title and the original character count, or `None` when the title
/// already fits.
pub fn truncate_title(title: &str) -> Option<(String, usize)> {
    let orig_chars = title.chars().count();
    if orig_chars <= MAX_TITLE_CHARS {
        return None;
    }
    let mut truncated: String = title.chars().take(MAX_TITLE_CHARS - 1).collect();
    truncated.push('…');
    Some((truncated, orig_chars))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_title_keeps_fitting_titles_and_caps_longer_ones_at_the_limit() {
        assert_eq!(truncate_title(""), None);
        assert_eq!(truncate_title(&"é".repeat(MAX_TITLE_CHARS)), None);
        for extra in [1, 2, 500] {
            let long = "é".repeat(MAX_TITLE_CHARS + extra);
            let (truncated, orig) = truncate_title(&long).expect("over the limit");
            assert_eq!(orig, MAX_TITLE_CHARS + extra);
            assert_eq!(truncated.chars().count(), MAX_TITLE_CHARS);
            assert!(truncated.ends_with('…'));
            assert!(long.starts_with(truncated.trim_end_matches('…')));
        }
    }
}
