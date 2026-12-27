# Todo

Work that Quire needs, most important first. Remove an item in the commit that finishes it, and keep no
record of finished work here. New features go in [docs/IDEAS.md](docs/IDEAS.md).

## Before release

## Release checks

- **Print the proof.** Calibration sheet, a Folio, and an Octavo on real printers.
- **Back on Android.** In Chrome on a real phone, press Back while a dialog refuses to close, then again.
  `useBackDismiss.ts` adds the history entry back without a tap, which Chrome may skip.
- **Slow tests under load.** While other builds ran, `spacingPractice.test.tsx` passed its 15-second limit,
  and "has nothing to apply while the ticked changes undo each other" in `TextDiffReviewBody.test.tsx` its
  60-second one (about 25 seconds on a quiet machine). Profile them, and keep the same limits and coverage.

## After release

- **3,000-chapter performance.** Run `make bench` on the baseline machine at `2026.12.24`.
  Profile the time to the first spread in Browser WASM, the time to the first imposed sheet in
  both runtimes, and peak core memory during structure inspection, editing, previews and project
  open. All nine exceed the December 16 baseline on that release. Keep the baseline for comparison.
- **Library font pushing a saved `.quire` over budget.** Save a book near the archive limit (256 MiB
  browser, ~2 GiB native), install a large library font in the family it uses, then reopen the `.quire`.
  Admission refuses it with the generic archive-too-large message; decide whether to name the library font
  in the error or open over budget with a warning.
- **Local Native crash recovery.** Write session drafts directly to disk in `quire-cli`, without
  transferring the archive over HTTP. Recover unsaved work after a reload or restart regardless
  of image size.
- **Fonts and Markdown (`DA-07`, `DA-12`).** Reconsider `pulldown-cmark` and loading web fonts as
  separate files for the next release. The optimized release WASM is about 15.4 MiB against a
  24.50 MiB limit.
- **Pull request checks (`DA-05`, `DA-06`).** Revisit CI triggers and add a Chromium smoke test
  for pull requests. Standard GitHub Actions runners are free for public repositories.
- **MCP tools and downloads (`DA-15`).** Revisit the `tools/list` byte limit to fit
  `set_nodes_excluded`, `split_paragraph`, `join_paragraph` and `move_figure` on both transports.
  In `crates/quire-cli/src/http/router.rs`, let HTTP MCP clients and browsers follow a PDF or
  export `download_url` at `GET /api/files/<token>` without supplying `Mcp-Session-Id`. Keep
  downloads isolated between sessions.
- **EPUB linked notes.** Give `note_links.rs` and `footnotes.rs` one shared decision about which
  element owns a note and whether it moves or stays. Cover an `<aside>` nested in a `<span>`
  inside its own noteref, notes in a skipped `<nav epub:type="toc">`, a declared `<aside>` with
  more than 12 anchored blocks containing only numbers, duplicate note IDs wrapped in links,
  and an empty element whose literal `%XX` ID collides with a decoded ID. Extend the warning
  for rich notes kept in place to wrappers with multiple blocks.

- **Parts with introductory text.** List each Part once in the Contents preview and match its
  estimated divider page before compilation to the printed page.
- **Chapter ornament resolution.** Check the DPI estimate for a `SamePage` heading when the
  preceding chapter ends with a full-page plate.
- **Empty nested Parts.** Make `preview_chapter` without `page_kind` skip the same empty third-level
  Part divider that compilation omits.

- **Print files made during a reset.** On Local Native, Studio fetches a signature PDF, the signatures ZIP, a
  test print and the calibration sheet after the engine made them. A print settings reset that commits in
  between lets the old file download under the new settings' name. Retire those renders when `resetSettings`
  commits (`layoutSlice.ts`), as the full sheets PDF already is.
- **Images inside a sentence.** EPUB and HTML import moves an image that stands inside a sentence below its
  text, with a warning. Keep it in the line instead: an `Inline::Image` in the core model that Typst sets,
  that Word, EPUB and Markdown read and write, and that the paragraph editor keeps.
- **EPUB stylesheets by chapter.** The import reads all the stylesheets of a book as one, in the order of
  their file names, whichever chapters link them (`scan_css_styles` in `css.rs`). When two chapters link two
  sheets that style the same class in different ways, both take the later sheet. Follow the
  `<link rel="stylesheet">` of each chapter in its own order, and parse a shared sheet once.
- **List numbers in Text view.** Studio's Text view numbers every ordered list 1, 2, 3 from 1, so a list that
  starts later, goes on after a picture, or counts in letters or Roman numerals does not match the printed
  page. Expose `start` and `list-style-type` through `ReadableBlock` (`crates/quire-core/src/edit/mod.rs`) and
  bind them in `web/src/features/canvas/ReadOnlyBlockContent.tsx`.

- **`HEAD` errors with a body.** `HEAD /api/asset` without a session, `HEAD /api/info` (404), and a
  cross-origin `HEAD` (403) send the error text after the headers, which HTTP forbids. `Rejection::for_method`
  leaves it out, but only some routes call it. Apply it where `router.rs` writes every rejection.
- **Local Native on a very busy computer.** Studio asks `/api/info` twice, for 1.2 and then 2 seconds
  (`PROBE_TIMEOUTS_MS` in `web/src/client/factory.ts`). When the engine answers later than that, the tab
  starts the browser engine and does not say why. Seen once, with 12 test browsers running.

- **Tutorial targets.** Open the tutorial on a phone and follow a step into the chapter drawer.
  Replace the remaining `data-testid` lookups in tutorial targeting with explicit tutorial targets.

- **Fold order for a stack folded together.** The sheets PDF is right for "fold each sheet, then nest", but a
  stack folded together scrambles Quarto and up with more than one sheet per signature. The owner chose to do
  nothing this release. Lean: fold steps in the print check and next to the Signatures dialog's Map view, a printed sheet
  label ("Sig 2, sheet 3 of 4, front"), and one sheet per signature by default for Quarto, Octavo and
  Sextodecimo. A "fold the stack together" method can come later; it takes days (core, creep, sewing marks,
  proofs, presets, sheet cap). Report: `/mnt/storage/quire-bizarro/fold-order-report.md` on bizarro, with the
  tests-only branch `fix/fold-order` (`stack_fold.rs`). Related:
  - The sheets per signature hint says the sheets "fold together", in all 5 locales.
    `docs/BINDING_STRUCTURES.md` says "nest the sheets, and fold", which holds only for Folio.
  - Every fold defaults to 4 sheets per signature (`imposeOptionsModel.ts`, `imposition.rs`), which makes 64-
    and 128-page signatures in Octavo and Sextodecimo.
  - Sheet view's "Sig 2 · Sheet 7/12" counts sheets across the book, not within the signature
    (`ImposedSheetView.tsx`).
  - No setting or note covers face-up printers that deliver the pile reversed.
  - On Quarto and up, a wrong flip edge shows as wrong page order, not as upside-down pages, so help that
    says "if backs are upside down, change the flip edge" misses it.
- **Calibration button alignment.** In Printer & Duplex at 1366 × 768 in German, Spanish and
  French, the download label wraps and leaves a gap next to the ruler icon. Centre the icon
  and label together. Check `auditLayout().offCentreControls` at desktop and phone widths.
- **Printer check after a paper or flip edge change.** Quire records `calibrated_portrait` but not the flip
  edge the check used. Switching the flip edge, or loading an old preset without `flip_edge`, keeps back
  offsets measured on the other edge, with no warning. Changing paper or flip edge leaves `printer_checked`
  as it is. MCP `compile_book` lists sheet-only warnings (`printer_not_checked`, `calibration_sheet_turned`)
  next to the reading PDF: filter them out, or mark them sheet-only. Ideas: a profile per printer, and "Use
  my last check". On phones, the Impose Options preview could give portrait sheets more height.
- **Calibration preview shows where the paper middle is.** Owner idea. Impose Options' duplex and calibration
  preview has no Y reference for Folio. Minimal first: a fixed paper-centre cross, or both midlines, behind
  the blocks when guides are on or while Image shift ΔX / ΔY is edited. It is a guide only, with no
  TypeScript copy of the `calibration.rs` geometry. Richer: a `Book` / `Test sheet` switch in the duplex
  preview toolbar, like Creep's `Sheet / Stacked / Edge`, which hover or focus on Download Calibration Sheet
  could peek at. The test sheet must be the core's rendered calibration sheet (Preview Fidelity), not a
  drawing.
- **Typesetting follows a fold change, like the margins do.** Owner idea. The margins keep their proportion
  from Folio to Quarto, but font size, leading and the other type settings stay the same: Folio →
  Sextodecimo with the same font size is not wise. Do not scale type with the page (11 pt × ¼ is unreadable).
  Suggest a size that keeps lines at about 45–75 characters, no smaller than about 7–8 pt, only for settings
  the user has not changed and only on a fold change. Pagination changes with it, so show what changed.
- **Imported fonts for the book title.** Owner idea. An imported font can be picked for chapter titles but
  not for the title page in Book Pages. One rule, every surface: every text role with a font choice lists
  imported fonts.
- **Fuzz the importers.** Use `cargo-fuzz` (needs nightly) on `.quire`, EPUB, and fonts first, then DOCX and
  PDF. Confirm each crash in a release build (`DA-11`).
- **Text that stays English or reads badly.** 17 warnings built with `StructuredWarning::general`, the Typst
  text inside the dropped content message, four strings with "(s)", field names without a label (image
  framing, `drop_cap.gap_mm`, `front_flyleaves`, `chapter_overrides`), and "entered" in the caption
  length message.
- **Markdown gaps.** `**bold *italic***` and `***a** b*` print stray asterisks, a two-space break after the
  second line of a list item is lost, and an unindented line after a list item becomes its own paragraph.
  A paragraph of ornaments typed as text (`* * *`, `❦`) comes back from an export as a scene break: Word and
  EPUB files mark such a paragraph, and Markdown has no mark for it.
- **Losses on export and re-import.** Word and Markdown body text is compared by count, not by value, so NBSP
  to space or é to e passes, and ruby readings are counted, not compared. Neighbouring lists, quotes and code
  blocks merge in Word and Markdown (7 books). ";" splits an author in Word (2). Word drops a code block's
  language (1). A broken 1×1 cover GIF gets the wrong warning (1). Picture-only WebP chapters are decoded
  twice on Replace (time only). The every-feature test book lacks a part with a left-out intro and a
  picture-only WebP chapter. Smaller:
  - A right-to-left book that names no page direction comes back with one. A book whose language was only
    read from its pages, such as a book of page images, comes back with it in the metadata.
  - The Tempest NBSP opening line (lean: a whitespace-only opening line), and the circle book's C1 control
    characters.
  - Stem buckets, a resolver comment, an NBSP edge run, and the Hebrew language code.
  - Neon's four Lows: caption raw compare, empty Emphasis, edge-trim asymmetry, and duplicate picture-only
    WebP chapters that do not pair after Word.
  - In a body table cell, a line break in a generated contents paragraph can survive DOCX re-import
    as a stray break (`tables.rs`).
  - Inside an `INDEX` field, a parent `TOC` instruction can interrupt a malformed `PAGE` field before
    its separator or end. The DOCX importer can then assign a later separator or end to the wrong field.
- **Typing in an exported Word file.** The styles of a plain manuscript file do not name the style of the next
  paragraph (`w:next`), so Enter after a chapter title starts another one. A file with the book layout has it
  for titles. The scene-break style lacks it in both files. The import then takes every paragraph in that style
  for a break and drops its words without a notice, unless it has a ruby, a note or a picture
  (`parser/paragraph.rs`).
- **Vertical EPUBs that name no page direction.** Quire starts them bound on the left, and an export binds them
  on the right (`export_binding` in `export/mod.rs`), as their text runs. Someone who wants the left gets the
  right in the exported file. Start them on the right in `ProjectSource::book_defaults`, and drop the exception.
- **Right-to-left alignment in Word files.** In a right-to-left paragraph, OOXML's `left` is the edge where
  lines start, which is the right-hand one. Quire writes and reads `left` and `right` as plain sides. Its own
  files come back unchanged, but LibreOffice shows their titles, subheadings and lists on the wrong side, and
  a file that follows the standard comes in mirrored. Change the export (`natural_jc` and `jc_val` in
  `export/docx/mod.rs`) and the import (`RawJc::to_text_align`) together, and keep reading files exported before.
- **Pictures at very small margins in Word files.** A Word file keeps margins of at least 2.54 mm and pages of
  at most 558.8 mm (`PageSetup`). Plates follow the page of the file. Pictures in the text (`body_w_mm` in
  `export/docx/mod.rs`), ornaments and page artwork (`emit_art` in `book_layout/artwork.rs`) still take the
  width of the printed page, so with smaller margins they reach past the line. A fix changes plain files too.
- **Word lists that share a definition.** Two `w:num`s over one `w:abstractNum` count on from each other in
  LibreOffice. Quire counts each on its own, so the heading after Chapter 1 can be Chapter 1 again
  (`NumberingTracker`).
- **Word content in several forms, outside the body text.** The body takes one form of an
  `mc:AlternateContent` (`parser/alternate.rs`). Table rows, table cells and notes read them all, so text
  whose forms stand there comes in twice. In the body, a chart or shape that is left out still counts as the
  form to take, so a picture of it in the next form is lost.
- **Word pictures whose file comes in several forms.** An `mc:AlternateContent` inside `pic:blipFill` or a VML
  drawing is not read as one. The import keeps the first relationship it finds there, so a picture whose first
  file is missing is lost, even when the next form names a good one (`parser/media.rs`). Try each form in turn.
- **A layout table that lost its only picture.** In the body, a form of an `mc:AlternateContent` that is a
  one-cell table around a picture leaves an empty grid when the picture fails. The grid counts as content, so
  the picture in the next form is lost (`parse_table` in `parser/tables.rs`).
- **A waiting paragraph beside a form that gives way.** A Word paragraph whose mark was deleted waits for the
  next one (`pending_deleted_mark_para`). A form of an `mc:AlternateContent` with only spaces can end that
  wait, which counts as its content and hides the picture in the next form. If the wait goes on, its space
  stays in the paragraph. Put the waiting paragraph back as it was when a form gives way.
- **Combining files that are bound on the right.** A combined import takes such a file for right-to-left
  text, so two English books bound on the right, or two vertical Japanese ones, become one book with
  horizontal right-to-left text (`work_is_rtl` in `importer/combine.rs`). Count the binding apart from how
  the text runs, and decide what a mixed set gets.
- **Automatic split misses some books.** In Markdown, Word, and HTML files, a cover image or a byline around
  a lone level 1 title keeps all the level 2 chapters in one. Images should not count as prose there, as they
  already do not for Parts (`leading_h1_allows_h2_split`). EPUB already falls back to its level 2 headings.
- **Subheadings bury chapters in a one-file EPUB.** With two or more level 2 headings anywhere, the level 2
  split wins, so eight level 1 chapters with two subheadings become three sections. The same text as HTML
  gives eight chapters. Comparing how many sections each split starts is not enough: it still fails with one
  subheading in each chapter. A title page, ten level 2 chapters, and a level 1 afterword must keep the ten
  (`split_lone_chapter_at_headings`).
- **EPUB chapters titled with separators.** A title made of `· · ·` or three spaced em dashes leaves no text
  after punctuation is folded, so the heading that repeats it stays under the title
  (`duplicate_leading_heading_range` in `importer/postprocess.rs`). `❦` and `* * *` work.
- **A contents page hides the text after it.** When headings split a one-file EPUB, a contents section takes
  a following level 1 heading with its text, and is then left out of print. Seen only in a book merged by
  hand. The split that follows a contents list already avoids this.
- **Replace by number without a version.** `replace_text` with `only` or `skip` should require
  `expected_state_version`, or an agent can replace the wrong match.
- **Review Words at compact widths.** At 1024 × 768 in German, the word beside the replacement
  field can shrink to `e…` for `etext` when Find & Replace is shown. The list and passage still
  show it in full. Let the actions wrap before a short word is truncated.
- **A search that only counts.** In a book with more than 100,000 chapters the counts can fill the whole
  report, so the core says how many titles and blocks match (`samples_total`) and lists none of them. Ribbon
  Find takes that for a failed read and shows nothing (`readChapterMatches` in `editReviewModel.ts`). Show the
  counts, and read the open chapter on its own, as later pages already are.
- **Unticking a change in a title reads the whole chapter.** A window that names blocks leaves the title out,
  so the review asks for the chapter and pages through every matching paragraph (`windowOf` in
  `editReviewModel.ts`, `useReviewSamples.ts`). The title is the first item, so read only that one.
- **A group put back many times.** `$1$1$1…` marks the same characters again for each group, before the size
  check can refuse the result (`lay_out` in `run_plan.rs`). Merge the ranges that overlap, or add up the
  lengths first and refuse from the total.
- **Tutorial: Skip step during a write.** A change still being written when the learner presses Skip step
  counts as the next step's work, so Repeat step there undoes both (`stepCheckpoints.ts`). The notice says
  so and Redo brings them back.
- **Tutorial: Repeat step after work done early.** Skip Fix the quotes, apply Smart Typography on Number the
  pages, go Back and edit a paragraph: Repeat step undoes both changes (`stepCheckpoints.ts`).
- **Tutorial: a stale quotes result.** Add words before the quotation, apply, then press Undo once; or apply,
  press Undo, then edit another paragraph. The step still says the pass was applied, because it compares
  Undo depths (`steps.ts`). The store would have to record the depth the pass produced.
- **Tutorial: smaller gaps.** The Before view's line-break difference. Craft Inspector's sticky header covers
  the drop-cap override select when scrolled, at 1024 and 1366 px. Kitchen Sink has no example for
  `useTrackedRect` and `useTrackedRects` (shared-kit rule).
- **A preview view that hides a setting.** In Illustrations, after a click on the Image tab, a change to
  Alignment or Fit stays on Image, which does not draw them, and nothing points to Page. Book Options and
  Book Pages outline the other view's tab on hover but not on keyboard focus (`QOptionsDialog.tsx`).
- **Ribbon and agent gaps.** Export cards and the dialog section rail show agents no selected state, so
  `query()` for "Quire book" or "Printed marks" returns nothing: register them as a radio group and tabs in
  the shared primitives. Agent `setOpen(false)` on the Export dialog reports "didn't take", and the dialog
  stays open. Ctrl+K "trim" ranks marks above Page size.
- **PDF clip note and short-ends readout.** Built choices kept under the release freeze, each with an
  alternative to weigh:
  - The quiet note keys on "ink unknown", not on a PDF source, so a typeset book shows it before its first
    full typeset. Alternative: key it on the PDF source.
  - The short ends and lone lines readout, and "Layout clean" with it, sit on the right beside the warnings
    pill. Alternative: keep them on the left after the state label.
  - The note reuses the warning's wording ("Move Image shift ΔX toward 0"). Alternative: a gentler sentence
    (1 new string, 5 locales).
- **`data-testid` in production code.** About 35 lookups use it, against AGENTS.md. Use refs or semantic
  attributes and add a lint rule. One of them couples the proofing review to test ids:
  `proofingReviewHooks.ts` finds the review dialogs and the left-pane drawer through raw
  `[data-testid=...]` selectors.
- **EPUB notes and contents splits on the tree.** Decide them before lowering, so `sections.rs` stops
  buffering and `lower.rs` shrinks. Needs a before and after run on the corpus, and books with notes in
  other files.
- **Tests that fail only under load.** They pass alone: e2e `06-craft-editors.spec.ts:903` (a toast
  intercepts a click), `06-craft-editors.spec.ts:987` (the in-use font confirm is missing),
  `16-image-framing.spec.ts:1791` (slider width endpoint), `11-dogfooding.spec.ts:119` (Hyphenate clicks
  against a 3.5 s budget), and vitest `tutorial/ledger.test.ts`, which times out under parallel load.
  `spacingPractice.test.tsx` is under Release checks.
- **Low Memory navigation tests.** After Low Memory frees the sheets PDF, `studioStore.editing.test.ts` checks
  that a re-impose keeps the physical sheet, that Design lands on its page, and that Manuscript opens its
  chapter. A re-impose after a page turn, a scroll or a Quick Preview page is still untested.
- **Studio first-visit bundle.** 1482.5 KiB, past the near-budget mark of 1445 KiB. The gate is 1520 KiB.
- **Error codes for a missing node.** `update_node`, `preview_chapter`, and sibling handlers return `invalid_input` instead of `SessionError::NodeNotFound` (`node_not_found`) for a missing node.
- **Fixed to Fit re-anchor rounding.** Switching the page from Fixed to Fit re-anchors it with a rounding
  step. Pin the round trip in a test.
- **Refusal names.** The empty-patch refusal and the `DA-15` transport refusals name their reason unlike the
  other refusals.
- **The `httpClient` relayout mirror.** `httpClient.ts` repeats relayout handling that the core could return.
- **Policy constants.** Some limits are still declared outside the core policy module, without a calibration
  note.
- **Page metadata.** Check the title, description and manifest fields in `web/studio.html` and
  `web/public/manifest.webmanifest` against the current product.
- **Unused WASM export.** No Studio code calls `admit_font_upload` from `quire-wasm`. Use it or remove it.
- **Hand-rolled SHA-256.** `crates/quire-core/src/sha256.rs` duplicates `sha2`, which is already in
  `Cargo.lock` through `lopdf`. Switch to `sha2` or record why not.
- **Text direction reset per volume.** A section reset should put back each volume's own text direction in a
  combined book.
- **Bookshelf and library wording.** Some strings say "library" for the Bookshelf, such as English
  `canvas.discardDraftTip` and `canvas.shelfCountNative`. Keep Bookshelf for books and Library for fonts,
  ornaments and presets. Also lowercase the "o" in `pt-BR.json:2362` and `es.json:2362` to match the dialog
  title.
- **Small accessibility polish.** Name the Print tab's Printer group launcher (`PrintTab.tsx`) after Impose
  Options, raise the coarse-pointer group launcher hit area (`buttons.module.css`) from 36×24 px to 44 px,
  and include the signature number in each row's `Jump to sheet` `aria-label` (`SignatureMap.tsx`).
- **Library upload on Welcome after session expiry.** In Local Native (`httpClient.ts`), uploading a font or
  ornament from Welcome after the 15-minute empty-session TTL throws `sessionLost` on the first attempt
  instead of retrying silently. Track `projectOpen` on `HttpClient` so `!projectOpen` retries.
- **Summary warning for removed title paragraphs.** `import_title_paragraph_removed` is emitted per chapter
  and shares the 256-warning cap; fold it into a single `push_structured_summary` with count and first title.
- **Broader `2026.11.29` archive fixture.** Add a second frozen `2026.11.29` fixture covering a PDF-source
  book, `woodcut_images` drop caps, `custom_signatures`, and `custom_fonts`.
- **Calibration sheet 1/4 and 3/4 fold rulers.** Consider optional quarter-fold rulers on the calibration
  sheet for Octavo and Sextodecimo scale checks.
- **Browser font recovery.** Check that a stale pre-dispatch retry preserves prior font failure
  evidence, including during archive loads. Read-only requests and dry runs should leave that
  evidence alone. Show the localized stale-preview error if retries run out.
- **Preview captions and estimates.** Check image overrides and paired captions at nested and
  top-level preview cutoffs. Count each caption once, keep it whole and compare the Studio and
  MCP estimates. Isolate slice selection from rendering and cache decisions in `typeset/mod.rs`
  while preserving the exact-proof and interactive-preview tests.
- **EPUB inline visibility.** Reuse the core visibility check in `xhtml/lower.rs` where equivalent.
