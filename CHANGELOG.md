# Changelog

Write changes a binder would notice under `## Unreleased`. Start with `### Highlights` using
one to six short bullets like the ones below. Keep each bullet within 100 characters, including
Markdown. The tag and GitHub release use only these bullets. Put longer notes under `### Details`
or another subsection.

## Unreleased

### Highlights

- **Spine preview** follows the binding direction and printed collation marks.

### Details

- In Signatures and Impose & Sewing Options, the first signature appears on the right
  for left-bound books and on the left for right-bound books. Both previews use the
  printed mark positions and omit steps obscured by sewing. Printed PDFs are unchanged.

## 2026.12.27

### Highlights

- **Review Words** flags scanning errors and checks spelling offline.
- **Proofing** uses one layout for all four tools.
- **Page numbering** can start at any chapter.
- **Library Assets** groups fonts, ornaments, artwork and dictionaries.
- **Ctrl+K** finds every setting in Book Options.
- **Duplex calibration** has separate horizontal and vertical rulers.

### Details

- **Page numbering.** In Book Options, choose where page numbers appear or turn them off.
  Start at the first page, the first chapter, or a chapter you pick. Set the first printed
  number and its size. Earlier pages stay unnumbered.
- **Proofing.** Find & Replace, Smart Typography, Review Words and Split Chapters share the
  same scope controls and inline Rules panel. Find and Replace stay visible as you review
  matches. Smart Typography shows the words around each punctuation change. Press Escape
  to close the panel and keep your place in the text. When a replacement leaves a blank
  line at the start or end of a code block, the preview now shows the same trimming as Apply.
- **Review Words.** Check for scanning errors (`l0ve`, `para- graph`), ebook markers and
  unfamiliar spellings from Manuscript or Print Check. Type a correction or choose a
  suggestion to preview it. Replace one occurrence or confirm **Replace all** after
  checking the scope and count. Extra matches in excluded chapters, code or longer
  words stay unchanged. When those matches can be checked individually, open **Find &
  Replace** from the confirmation to inspect them. They start unchecked. Go back to
  **Review Words** to pick up your draft. Change the book language in the dictionary panel.
  **Allow in book** saves a spelling in the `.quire` file. Replacements and allowances
  support Undo. **Hide for now** leaves the book unchanged. Undo brings back the hidden
  word at the same occurrence.
- **Library Assets.** Manage fonts, initials, ornaments, page artwork and dictionaries in one
  place. Review Words can use an installed dictionary or download a verified starter pack
  for offline use in US or British English, Brazilian Portuguese, Spanish, French or German.
  Library Assets also accepts custom Hunspell `.aff` and `.dic` pairs and `.oxt` or `.zip`
  archives. Closing the library or Book Options returns you to Review Words when you
  opened it there.
- **Complete `Ctrl+K` Command Palette indexing.** Every Book Options control (including book
  language, hyphenation, typography, chapter headings, running headers, drop caps, page numbers,
  and ornaments) plus **Review Words** and **Dictionaries** is now searchable from `Ctrl+K`.
- **Redesigned duplex calibration sheet.** Replaced the overlapping center grid and front box with
  an open center bullseye, separate single-sided `BACK X` and `BACK Y` rulers (0.5 mm ticks
  numbered every 2 mm), longer front and back crosshairs that keep crossing the scales under full
  printer drift, and clean 1 mm corner ticks with a back-face note on reading skew versus paper
  shrink.
- **Restored the missing placard in Chapter III of the tutorial sample book.** *The Canterville
  Ghost* now includes the "YE OTIS GHOSTE" placard after "he read these fearful words:--".

## 2026.12.24

### Highlights

- **EPUB fidelity:** Preserves CSS class and inline italics/bold, detects EPUB 2 and Calibre linked
  footnotes, keeps rich notes (images, tables, code) in flow, and warns when inline images move.
- **Word Book Layout & styles:** Optional **Include book layout** in Word export (skipped on
  re-import), plus font requests, line spacing, mirror margins, widow control, and improved Word
  list and heading import.
- **Regex Find & Replace & chapter splitting:** Regular-expression search and replace (`$1`, `$$`)
  keeping formatting and ruby, plus splitting chapters at any paragraph or scene break.
- **Page design & Print controls:** Title, divider, and end-page ornaments and hairline rules, `!`
  page exclusions in source ranges, full Page & Paper button on Print, and an always-reachable
  Format Guide.
- **2 GiB streaming & faster Studio:** 64-bit Local Native streams files up to 2 GiB with faster
  EPUB import, typesetting, imposition, and bookshelf saves; fixes view-switch flicker, warns on
  unsaved `>= 4 MiB` Local Native books, and keeps update notices until dismissed.
- **MCP change:** `split_chapter_at_heading` was renamed to `split_chapter`.

### Before you update

- **MCP `split_chapter_at_heading` is now `split_chapter`.** It takes `block_indices`, the
  `expected_state_version` from `read_chapter`, and `keep_blocks` to keep the blocks as text. Let your
  client read the tool list again.

### Import and export

- **EPUB import keeps the italics and bold that a stylesheet sets.** Many publishers mark thoughts, letters
  and emphasis with a class instead of an italic tag, and those passages came in as plain text. Styles set
  on the element itself count too, also in footnotes, and upright text inside an italic passage stays
  upright. Chapter headings, captions and table header cells keep the look that Quire gives them.
- **EPUB import finds more footnotes.** A note no longer needs EPUB 3 markup or a file with "note" in its
  name: Quire also reads the note classes of older books, and a short paragraph whose link leads back to the
  number that cites it, in the same chapter or in another file. They print at the foot of the page, and a
  "Notes" heading or chapter that has given up all its notes is left out. The import report counts both, so
  look there if a book links its own paragraphs back and forth by number.
- **A note with a picture stays in the text on EPUB import.** The picture used to be lost. A note with a
  table, a heading or preformatted text stays too, with its lines as they were. A note from a file outside
  the reading order prints in a section after the book. The number that cites the note stays as text, and
  the import report counts these notes.
- **EPUB and HTML import says when it moves a picture out of a sentence.** The picture goes below the text it
  stood in, and one warning counts them for the whole book.
- **Include book layout in a Word export.** Studio exports a clean, editable `.docx` by default. In
  Export, choose Word manuscript and turn on Include book layout to carry over chapter breaks,
  running heads, page numbers, contents and the book's title, added, divider and end pages. MCP
  `export_manuscript` takes `include_book_layout` for the same option. For a project split into
  several books, Full Book uses Book 1's layout settings. If you include Contents, accept Word's
  prompt to update fields when you open the file to fill in page numbers. In LibreOffice, use
  Tools > Update > Indexes and Tables. Both editors reflow the text. Export a Reading PDF for the
  exact page breaks in Spread. On re-import, Quire skips the pages and running heads it generated.
- **Word export carries over your text styles.** The file requests your fonts for text, chapter titles and
  code, keeps your line spacing with no extra gap between paragraphs, and follows the widow guard. Inner and outer
  margins change sides on facing pages, and a scene break shows your own characters. Word shows your fonts
  only where they are installed.
- **Word export refuses a book that needs more document parts than Quire reads back.** A file from Quire can
  refer to at most 16,384 distinct parts, such as pictures, headers and footers. A picture that you use many
  times counts once. The pictures past the limit were missing when you opened the file again. Export one
  volume at a time instead.
- **Subheadings keep their level in a Word file that Quire exported.** Those in the introduction of a nested
  part came back too deep, and the smallest ones one level up when you asked for the chapters at level 2.
- **Word import keeps the paragraphs you set to the left.** Where their style is justified or centred, they
  lost that alignment when most of the document had it.
- **Word import numbers lists and headings that use a named list style.** Those lists came in with bullets,
  and those headings without their numbers.
- **Word import counts the way Word does.** Headings and list items of one list count on from each other, a
  heading style gets the level that the list gives it (1, 1.1, 2, where it was 1, 2, 3), and a level that
  never starts again keeps counting in headings too.
- **Word import no longer makes up "Chapter 1".** An empty heading whose list has no number to show stays
  untitled, and the book shows its own label for it.
- **Word import warns about every picture that it cannot find.** One with a broken link inside the file, or
  with no link at all, was left out in silence. One that the file keeps in two forms is reported only when
  neither form has it. The warning about a missing footnote or endnote now comes in your language.
- **A field without an end in a Word table hides no more than its cell.** It hid the rest of the book, or of
  the note that the table is in. An index or a contents list that runs over several paragraphs of a note is
  now left out whole.
- **A line of ornaments that you typed as text stays text.** With wide gaps between the ornaments, it came
  back from a Word or EPUB export as a scene break. In any Word or EPUB file, one with a ruby reading or a
  footnote now stays in the book with both, also beside the heading that names its chapter.
- **A book bound on the right can read from left to right in exports.** The Word, EPUB and Markdown files of
  a translated manga had their text set from right to left.
- **Exports keep the side that your book is bound on.** A book with vertical text and its spine on the left
  was exported with the spine on the right. So was a right-bound book that you had set to the left.
- **Every import says when it moves the spine to the right.** Text that runs from right to left starts bound
  on the right, also when the file binds it on the left. Only EPUB import said so.
- **Open the Format Guide** from the bookshelf, Help in Settings, the command palette, Export or
  Replace Source. It explains what Quire keeps on import. Export points to Reading PDF and Typst
  source for the exact Spread layout. The guide explains both Word export options and what Quire
  skips when you bring the manuscript back.

### Edit and proof

- **Find and replace with a regular expression.** Turn it on under `Aa.*` beside the search field in
  Manuscript, or with the find options in Find & Replace. `$1` in the replacement puts back the first group,
  and `$$` writes a dollar sign. Words a pattern puts back keep their italics, bold, ruby readings and line
  breaks, also when they change places, and a match never crosses a footnote. An unfinished pattern is
  explained beside the field. MCP `replace_text` takes `regex` too, and a dry run without `replace` only
  searches.
- **Find & Replace marks a change that crosses a line break.** It was counted but not marked, and After showed
  the old text. A change across italics or bold now reads as one mark, and After shows a code block with the
  tabs and blank lines that the edit stores. Leave one change out of a code block, and the list, the count
  and After follow with what that does to the others.
- **Find & Replace shows its matches when a replacement would leave a chapter without a title.** It said that
  nothing matched, also when you had not typed a replacement yet. It now names the chapter, and waits with
  Apply until you type one or uncheck the title. A dry run of MCP `replace_text` lists these chapters in
  `emptied_titles`.
- **A replacement that changes nothing is not an edit.** Find & Replace lists only what a replacement
  changes. Applying one that puts back the same text keeps Redo and the typeset book.
- **Split a chapter at any paragraph, not only at a heading.** A heading or short paragraph becomes
  the new chapter's title, and a scene break starts an untitled chapter.

### Shape the page and print

- **Add ornaments and hairline rules to title, divider, and end pages.** In Book Pages, choose Ornament
  to place an image above, below, or behind the title. Each page type has its own settings.
- **The rule under a divider title now prints 4 mm below it,** about 6 mm closer than before. The gap in
  that section moves it.
- **Book Pages lists the divider of a part with its own introduction before that introduction,** also in a
  book that holds only the introduction, and shows a preview of it.
- **Leave pages out of the source page range with `!`.** `!1` prints every page but the cover, `!1, !200`
  drops both covers, and `1-20, !5` takes page 5 out of a range. A range that leaves no page is refused
  with a message that says so.
- **Page & Paper has a full button on Print,** beside the paper size and fold.
  For imported PDFs, the Design tab is disabled, so use Print to change the paper size and page fit.

### Studio and performance

- **Stream large files up to 2 GiB on 64-bit Local Native.** Illustrated manuscripts, `.quire` archives and
  source PDFs up to 2 GiB (with single media entries up to 256 MiB) stream directly instead of buffering
  whole copies in memory. Browser Mode keeps its 128 MiB PDF and 256 MiB archive limits and refuses
  oversized drops before they exhaust tab memory.
- **Faster imports, typesetting, imposition and Local Bookshelf saves.** Local Native parses EPUB chapters
  in parallel, caches chapter metrics and previews, prunes unused PDF resources while streaming imposed
  sheets, keeps grayscale JPEGs compact, and writes Local Bookshelf checkpoints with hard links and cached
  covers.
- **Keep your place when changing views.** Switching chapters or moving between Manuscript,
  Design and Print no longer flashes the opening page or the previous chapter.
- **Local Native warns when crash recovery is unavailable.** For books with 4 MiB or more of
  images or PDF data, the first unsaved edit offers a Save button for the Local Bookshelf.
- **Update notices stay until you act or close them.** Local Native can remind you about the
  same release on the next startup check after 24 hours. Turn off automatic checks in
  Settings under Help to stop reminders.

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
