# Todo

Work that Quire needs, most important first. Remove an item in the commit that finishes it, and keep no
record of finished work here. New features go in [docs/IDEAS.md](docs/IDEAS.md).

## Before release

- **The local server loses its upload folder.** If something cleans the temp folder, every import fails
  until a restart. One session can also evict another session's unread upload or unfetched output
  (`crates/quire-cli/src/files.rs`).
- **Left-out chapters use up a number.** Leaving out a translator's note makes the first chapter "2". A
  left-out chapter, also inside a left-out Part, uses no number; later volumes keep counting.
- **Split into Books by keyboard.** After a mouse scroll, Tab can skip the list. The grid has no cells for
  a screen reader, the page estimate is a button that does nothing, and focus is lost when a handle is
  deleted.
- **Hidden text after an unclosed `<script>` or `<style>`.** Warn; do not change where the hidden text ends.
- **Heading policy without its level.** Keep the chosen policy and add a counted warning that names the
  levels the file has. Plain text and Markdown must treat `h1_parts_h2_chapters` alike, and
  `every_importer_applies_or_reports_the_structure_policy` needs a file without the chosen level.
- **Text too long for an added page.** A long dedication prints into the bottom margin with no warning;
  only text past the trim edge is caught. Add a counted warning that opens the page's settings.
- **Title pages left out without a reason.** List them in the structure report with the reason. Leaving out
  all listed boilerplate must not remove a title page the user put back (`detect_boilerplate`).
- **Signature diagram text on phones.** Labels and numbers inside the drawing are 4 to 6 px tall at 390 px.
  Move the labels below the drawing as text that wraps, and make the numbers readable. Compare on `/polish`.

The last five add text in every locale, so they wait for the tutorial branch to merge.

## Release checks

- **Print the proof.** Calibration sheet, a Folio, and an Octavo on real printers.
- **Back on Android.** In Chrome on a real phone, press Back while a dialog refuses to close, then again.
  `useBackDismiss.ts` adds the history entry back without a tap, which Chrome may skip.
- **Changelog, security contact, dependency checks, and the old polish ledger.** `CHANGELOG.md`,
  `SECURITY.md`, advisory and licence checks in CI, and `docs/polish-ledger.md`.
- **Chapter spacing test under load.** `spacingPractice.test.tsx` passed its 15-second limit while other
  builds ran. Profile it, and keep the same limit and coverage.

## After release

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
- **A contents page hides the text after it.** When headings split a one-file EPUB, a contents section takes
  a following level 1 heading with its text, and is then left out of print. Seen only in a book merged by
  hand. The split that follows a contents list already avoids this.
- **An emptied first paragraph removes the drop cap.** `opening_paragraph` should skip invisible
  paragraphs. Share the visibility walk between `quire-core` and the EPUB importer.
- **Contents depth for books with parts.** The Studio picks depth 2 and the core picks 1, so an agent gets a
  contents page with only the parts. Move the rule into the core.
- **Replace by number without a version.** `replace_text` with `only` or `skip` should require
  `expected_state_version`, or an agent can replace the wrong match.
- **`data-testid` in production code.** About 35 lookups use it, against AGENTS.md. Use refs or semantic
  attributes and add a lint rule.
- **EPUB notes and contents splits on the tree.** Decide them before lowering, so `sections.rs` stops
  buffering and `lower.rs` shrinks. Needs a before and after run on the corpus, and books with notes in
  other files.
