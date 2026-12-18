# Todo

Work that Quire needs, most important first. Remove an item in the commit that finishes it, and keep no
record of finished work here. New features go in [docs/IDEAS.md](docs/IDEAS.md).

## Before release

## Release checks

- **Print the proof.** Calibration sheet, a Folio, and an Octavo on real printers.
- **Back on Android.** In Chrome on a real phone, press Back while a dialog refuses to close, then again.
  `useBackDismiss.ts` adds the history entry back without a tap, which Chrome may skip.
- **Chapter spacing test under load.** `spacingPractice.test.tsx` passed its 15-second limit while other
  builds ran. Profile it, and keep the same limit and coverage.

## After release

- **A preset resets the printer calibration.** A preset that supplies any imposition setting replaces the
  whole imposition (`apply_imposition_from_preset`), so an older or sparse preset sets the back offset and
  Center X and Y to 0. Keep those fields unless the preset supplies them, with `supplies_setting`.
- **Fuzz the importers.** Use `cargo-fuzz` (needs nightly) on `.quire`, EPUB, and fonts first, then DOCX and
  PDF. Confirm each crash in a release build (`DA-11`).
- **Text that stays English or reads badly.** 18 warnings built with `StructuredWarning::general`, the Typst
  text inside the dropped content message, four strings with "(s)", field names without a label (image
  framing, `drop_cap.gap_mm`, `front_flyleaves`, `chapter_overrides`), and "entered" in the caption
  length message.
- **Markdown gaps.** `**bold *italic***` and `***a** b*` print stray asterisks, a two-space break after the
  second line of a list item is lost, and an unindented line after a list item becomes its own paragraph.
- **Automatic split misses some books.** In Markdown, Word, and HTML files, a cover image or a byline around
  a lone level 1 title keeps all the level 2 chapters in one. Images should not count as prose there, as they
  already do not for Parts (`leading_h1_allows_h2_split`). EPUB already falls back to its level 2 headings.
- **Subheadings bury chapters in a one-file EPUB.** With two or more level 2 headings anywhere, the level 2
  split wins, so eight level 1 chapters with two subheadings become three sections. The same text as HTML
  gives eight chapters. Comparing how many sections each split starts is not enough: it still fails with one
  subheading in each chapter. A title page, ten level 2 chapters, and a level 1 afterword must keep the ten
  (`split_lone_chapter_at_headings`).
- **A contents page hides the text after it.** When headings split a one-file EPUB, a contents section takes
  a following level 1 heading with its text, and is then left out of print. Seen only in a book merged by
  hand. The split that follows a contents list already avoids this.
- **An emptied first paragraph removes the drop cap.** `opening_paragraph` should skip invisible
  paragraphs. Share the visibility walk between `quire-core` and the EPUB importer.
- **Contents depth for books with parts.** The Studio picks depth 2 and the core picks 1, so an agent gets a
  contents page with only the parts. Move the rule into the core.
- **Replace by number without a version.** `replace_text` with `only` or `skip` should require
  `expected_state_version`, or an agent can replace the wrong match.
- **Tutorial: Skip step during a write.** A change still being written when the learner presses Skip step
  counts as the next step's work, so Repeat step there undoes both (`stepCheckpoints.ts`). The notice says
  so and Redo brings them back.
- **Tutorial: Repeat step after work done early.** Skip Fix the quotes, apply Smart Typography on Number the
  pages, go Back and edit a paragraph: Repeat step undoes both changes (`stepCheckpoints.ts`).
- **Tutorial: a stale quotes result.** Add words before the quotation, apply, then press Undo once; or apply,
  press Undo, then edit another paragraph. The step still says the pass was applied, because it compares
  Undo depths (`steps.ts`). The store would have to record the depth the pass produced.
- **A preview view that hides a setting.** In Illustrations, after a click on the Image tab, a change to
  Alignment or Fit stays on Image, which does not draw them, and nothing points to Page. Book Options and
  Book Pages outline the other view's tab on hover but not on keyboard focus (`QOptionsDialog.tsx`).
- **`data-testid` in production code.** About 35 lookups use it, against AGENTS.md. Use refs or semantic
  attributes and add a lint rule.
- **EPUB notes and contents splits on the tree.** Decide them before lowering, so `sections.rs` stops
  buffering and `lower.rs` shrinks. Needs a before and after run on the corpus, and books with notes in
  other files.
