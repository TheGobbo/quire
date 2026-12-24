# Changelog

What changed for people who use Quire, newest first. Write under `## Unreleased` when a change is
one a binder would notice. `make release` renames that heading to the version and copies the section
into the release tag, which is where the GitHub release notes come from.

## Unreleased

### Before you update

- **MCP `split_chapter_at_heading` is now `split_chapter`.** It takes `block_indices`,
  `expected_state_version` from `read_chapter`, and `keep_blocks`. Let your client read the tool list
  again.

### Import and export

- **Include book layout in a Word export.** Clean editable `.docx` stays the default. Turn on
  Include book layout in Export (or `include_book_layout` in MCP `export_manuscript`) to carry over
  chapter breaks, running heads, page numbers, Contents, and title, added, divider and end pages;
  Quire skips its generated pages and running heads on re-import.
- **Word export keeps your text styles.** Exports request your body, heading and code fonts, match
  line spacing with no extra paragraph gaps, follow widow control, mirror inner and outer margins,
  and keep custom scene-break glyphs.
- **EPUB import keeps stylesheet italics, bold and more footnotes.** Class-based and inline emphasis
  now survive import (including in footnotes), older EPUB 2 and Calibre note classes and reciprocal
  backlinks become footnotes, and rich notes with pictures, tables, headings or preformatted text
  stay in flow instead of losing content.
- **Always-reachable Format Guide.** Open it from the bookshelf, Settings, the command palette,
  Export or Replace Source to see what each import and export format keeps or drops.

### Edit and proof

- **Find and replace with regular expressions.** Turn on `Aa.*` in Manuscript search or Find &
  Replace (`$1` capture groups, `$$` literal dollar, preserving italics, bold, ruby and line breaks,
  also in MCP `replace_text`).
- **Split a chapter at any paragraph.** Split at headings, short paragraphs or scene breaks, not
  only headings.

### Shape the page and print

- **Ornaments and hairline rules on title, divider and end pages.** Place an image above, below or
  behind the title in Book Pages, with independent settings per page type.
- **Exclude pages from source page ranges with `!`.** Use `!1`, `!1, !200`, or `1-20, !5` to leave
  covers or individual pages out of print.
- **Full Page & Paper button on Print.** Imported PDFs can adjust paper size, fold and page fit
  directly from the Print tab.

### Studio and performance

- **Stream large files up to 2 GiB on 64-bit Local Native.** Illustrated manuscripts, `.quire`
  archives and source PDFs up to 2 GiB (single media up to 256 MiB) stream directly instead of
  buffering whole copies in memory. Browser Mode keeps its 128 MiB PDF and 256 MiB archive caps and
  refuses oversized drops early.
- **Faster imports, typesetting, imposition and Local Bookshelf saves.** Parallel native EPUB
  parsing, cached chapter metrics and previews, streaming PDF imposition with resource pruning,
  compact grayscale JPEGs, and hardlinked bookshelf checkpoints.
- **No view-switch flicker, clearer recovery and update notices.** Switching chapters or tabs keeps
  your place without flashing page 1. On Local Native, the first unsaved edit on books with 4 MiB or
  more of images or PDF data warns and offers a Save button. Update notices stay on screen until you
  act or close them, with 24-hour reminders on Local Native (opt out in Settings under Help).

<details><summary>Detailed fixes and edge cases</summary>

- **Word import:** Keeps left-aligned paragraphs inside justified or centred styles; numbers lists
  and headings that use a named list style and counts linked heading/list levels the way Word does;
  stops inventing "Chapter 1" for empty numbered headings; warns on every missing image (only when
  neither fallback branch supplies it) and localizes missing-note warnings; keeps subheading levels
  and multi-paragraph table/note fields intact on round-trip; refuses Word exports that exceed the
  16,384 distinct-part import cap.
- **Word Book Layout notes:** For multi-book projects, Full Book uses Book 1's layout settings.
  Accept Word's prompt to update fields (or Tools > Update > Indexes and Tables in LibreOffice) to
  fill in Contents page numbers; export a Reading PDF for exact Spread pagination.
- **EPUB and HTML import:** Emits a single book-wide warning when mid-sentence images move below
  their paragraph; drops emptied "Notes" headings and reports inferred and kept rich notes in the
  import summary.
- **Ornaments, ruby and binding direction:** Literal ornament lines (including with wide gaps, ruby
  readings or footnotes) stay text on Word and EPUB round-trips; right-bound exports keep LTR text
  for translated manga and preserve left/right spine settings; every import reports when RTL text
  moves the spine to the right.
- **Find & Replace:** Marks multiline and cross-emphasis matches accurately (showing tabs and blank
  lines in code blocks); lists matches that would empty a chapter title and holds Apply until fixed
  (`emptied_titles` in MCP `replace_text`); skips no-op replacements without clearing Redo or the
  compiled book.
- **Book Pages:** Divider hairline rules now sit 4 mm below the title (adjustable via gap); parts
  with introductory text list and preview their divider before the introduction, even in an
  introduction-only book.

</details>

## 2026.12.20

### Before you update

- **Finish a book you are halfway through printing from the PDF you started with.** Line breaks, page
  counts and signatures can differ when this version typesets the same book. Keep that PDF, or keep the
  old desktop app until the book is done.
- **`quire serve --lan` and its access token are gone.** The local server now answers only on your own
  computer. To use it from another device, open an SSH tunnel or use `adb reverse`. "Run it" in the
  README links the commands.
- **MCP tools changed.** Several tools were split or renamed, and their fields are stricter. Let your
  client read the tool list again.
- **New books flip on the long edge.** Double-sided printing now turns the sheet on its long edge, as
  most printers do. Books you saved before keep the edge they had.
- Books saved by Quire 2026.11.29 open here with every setting they had. A `.quire` file saved by this
  version may not open in an older Quire. From now on, when Quire cannot read a file because it comes
  from a newer version, it says so. A file from a newer version that Quire can read opens with a
  warning that the settings it does not know are dropped when you save it.

### Bring in more kinds of manuscript

- Open Word (`.docx`), Markdown, plain text and HTML files as well as EPUB and PDF.
- Combine several files into one book, or add a file to the end of the book you have open.
- Replace the manuscript with a corrected copy and keep your settings, pictures and captions. Quire
  shows what it can carry over and asks about anything it is unsure of.
- Fix chapters that came in wrong: merge one into the chapter before it, or split it at a heading.
- EPUB import copes with more real books: damaged markup, footnotes, cover pictures, aligned text,
  verse and preformatted text.
- A chapter's first line stays when it only resembles the chapter title, as in a poem titled by its
  first line. When Quire removes a first paragraph that repeats the title exactly, it says so.
- Quire tells you when an EPUB hides text behind an unclosed tag, when your heading choice uses a level
  the file does not have, and why a title page from your file is left out of print.
- Export the edited manuscript as EPUB, Word, Markdown or Typst source. Opening an export again now
  brings back much more of the book, though some details can still change. Markdown export says what it
  had to drop.
- Replacing the manuscript with Quire's own export keeps the chapters you left out of print, and finds
  each picture by what it shows, even in another file format.

### Shape the page

- Choose the language each book is set in. It sets hyphenation, quotation marks and automatic titles.
- Pick a font and an ornament for chapter headings, chapter labels, an accent ink, running head
  styles and a code font.
- Page & Paper holds the paper and fold, the outer sheet margin, how pages scale and sit in their cells
  on the sheet, the binding and text direction, and the page size and margins, beside a drawing of the
  pages on the sheet. An imported PDF uses it too, for the paper, fold, fit and binding direction.
- Quire warns as soon as the text direction and the binding direction disagree, before you typeset.
- A new book's page fits the paper and fold. Change the fold and the page and margins follow. A page
  size you pick or type stays yours.
- Quire says when a page is too big for the paper and fold and how to fix it, and warns when the text
  column gets too narrow.
- Add your own pages, such as a dedication, credits or a note on the back of the title page.
- A book with parts gets two levels in its Contents by default: the parts and their chapters.
- Reset in Page & Paper, Book Options and Impose Options puts back only the section you have open. A
  right-to-left book stays right-to-left.
- Save your style and print settings as a preset and use them on another book. Each book keeps its own
  printer check.
- Edit bold, italic and alignment in the Text view, and review Find & Replace and Smart Typography
  changes in place before you accept them.

### Work on the pictures

- Crop and place a picture by dragging it. The original stays untouched.
- See the resolution a picture really prints at, and set the limit for many pictures at once.
- Download all pictures, fix them elsewhere and bring them back together, with a review first.
- Very large scans no longer stop an import. Quire keeps the original and marks its place.

### Check it before you print

- See the front and back of a sheet side by side, and how creep builds up inside a signature.
- Let Quire work out creep from your paper's thickness.
- Set how sheets gather in one place, Signatures: presets and sizes, the page range, blank pages and
  flyleaves, beside the folded signature and a map of every signature, each with its own PDF.
- Print Sheets PDF opens a short check first: your sides, paper and fold, each with a Change button,
  and what Craft Inspector still shows.
- Print the test sheet and fold it to find where your printer puts the page. Move the whole print with
  Image shift ΔX and ΔY, and Quire warns if the move would cut a page or a mark.
- Enter the test sheet's readings in Impose Options, or say your printer prints true. Until you do,
  every sheets download warns you.
- The test sheet prints the Image shift and Back offsets it was made with and the size of its frame,
  so a ruler shows it printed at 100%. Ticks at each paper edge show how much of the edge your printer
  cannot print. Sheets and test sheet PDFs record their print settings in the PDF's keywords.
- Warnings now say where the problem is and take you there: widows and orphans, cut-off text, low
  resolution, characters a font lacks, marks that do not fit, and text too long for an added page.
- Short chapter endings show in the status bar on phones too.
- Quire warns you when pages are hidden, chapters belong to no book, or only part of a book is
  selected.
- Many fixes to imported PDFs: page size, rotation, mixed paper sizes and form fields.

### Save and come back

- Books you work on in the browser now have a shelf, like the one in the desktop app.
- Saving in two tabs no longer overwrites newer work, and unsaved text is offered back to you.

### A clearer Studio

- A new look, with a choice of accent colours and light and dark rooms around the paper.
- The Studio works on phones and small screens.
- Spanish, French and German join English and Brazilian Portuguese.
- The dialogs share one layout, and their diagrams show what each setting does.
- The tutorial now takes you from a sample book to a finished print file. It shows one task at a time,
  points at the button it names, marks what changed on the page, and lets you repeat a step.
- The ribbon has four tabs, File, Manuscript, Design and Print, and each working tab opens its own view
  of the book. A PDF you only impose opens on Print. Export offers the `.quire` file and the Reading PDF
  beside the manuscript formats.
- Fonts & Ornaments opens from the welcome screen too, with no book open.
- Some labels use plainer words: Tracking is now Letter spacing, and Leading is Line spacing. Ctrl+K
  still finds the trade words.
- Messages stay on screen long enough to read.
- Large books are much faster to open, split and edit.

### Safer with files from strangers

- A font that crashes Quire is set aside the next time you open it, and you can turn it back on.
- Damaged or oversized files are refused with a reason instead of filling the memory.

## 2026.11.29

The first release: EPUB typesetting, PDF imposition into Folio, Quarto, Octavo and Sextodecimo
signatures, in the browser or as a desktop app.
