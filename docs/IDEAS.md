# Ideas

New features that nobody has committed to. Work that Quire needs is in [TODO.md](../TODO.md).
An idea moves there when the owner picks it, after real binders ask for it. An idea that no binder
asks for can be deleted.

## Import

- **Options when importing one file or appending.** Choose how headings split the book, and which book
  an appended file joins. The store already accepts `structure_policy`, `combine_mode`,
  `target_volume_id`, and `new_volume_title`; Replace Source and Combine already offer them. It needs a
  new dialog, compared on `/polish` first. It would also let a contents-list entry with no heading
  (page-anchored appendices) become a split point.
- **Direct `.odt` import.** Today an `.odt` gets a clear message that asks for `.docx`.

## Page and type

- **Scene breaks at page edges.** Warn when a scene break lands at the top or bottom of a page, worst at
  the foot of a right-hand page, with a jump to it from the Craft Inspector.
- **Plates that float.** Let a full-page illustration move past the current paragraph instead of leaving
  a gap (`plate_flow`: `in_place` or `defer`).
- **Inline code in a code font.** `<code>`, `<tt>`, and Markdown backticks print in the body font today.
- **Footer ornament and binder credit.** An optional vignette beside the page number, and a small credit
  in the inner footer.
- **Typography for one chapter.** A different font family or an italic chapter. Today a chapter can change
  only its leading and tracking. `DA-09` rules out font overrides for one paragraph.
- **Verse switch for one paragraph.** Setting the paragraph's alignment already turns the verse rule off.
- **Leave one chapter unnumbered.** Keep it in print without a chapter number.

## Imposition and printing

- **Two PDFs for manual duplex.** Offer one ZIP with all fronts in one PDF and all backs in
  another. Respect the selected back order so the binder can reload the stack and print the
  second file without choosing page ranges.
- **Contact sheet.** A scrolling grid of small spreads and sheets for the whole book. Rendered pages must
  stay within the WASM memory limits.
- **Separate sheets with images.** Export text sheets for a laser printer and image sheets for an inkjet.
- **Small book, 6 pages per side.** Needs new fold anchors, the signature diagram, the Signatures Map, and
  all locales. Zines and ganged layouts stay out of scope.
- **Punching template for single-leaf bindings.** A vector PDF like the calibration sheet (`DA-03`) for
  stab, overcast, and screw-post bindings. Quire has no single-leaf mode yet, so that comes first.

## Studio

- **Inches.** A display preference, millimetres by default. The core, archives, and MCP stay in
  millimetres, and caliper and creep always show millimetres.
- **One notice component.** About 13 warning banners have their own styles. One `QNotice` with clear levels
  (note, advice, risk) would replace them, with one table that gives each warning its action.
- **Fix a typo inside a quote or list.** Text only, with no list or table editing (`DA-09`).
