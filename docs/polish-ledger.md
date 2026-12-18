# Design Decisions: Theme Slice 7

What the owner decided in the live polish pass of December 2026, kept so that nobody asks twice or
reverses a pick by accident. Open work is in [TODO.md](../TODO.md). How candidates are compared is
in [web/src/dev/polish/README.md](../web/src/dev/polish/README.md).

`main` holds the pass as topic commits, so the commit hashes below do not resolve there. They
resolve on the branch `archive/2026-12-slice-7`. The pass's test and review log is in this file's
older version: `git show 12b204a4:docs/polish-ledger.md`.

## Settled rules

Design picks that apply across surfaces. Add a line when the owner decides one.

| Rule | Decided in | Defined in |
|---|---|---|
| Warm cream keeps the original light and dark surfaces, lighting and paper. Dividers mix chrome with ink across every accent. Forest is the default. Dialog and sheet headers keep their accent edge. | Paper and workbench D, supersedes the ROOM-1 hairlines | `web/src/styles/tokens.css` (`--q-border-subtle`, `--q-overlay-edge`), `web/src/theme/accents.ts` |
| Preview highlights (hover, linked) use `--q-figure-accent`; guides (fold, trim, margin, crop) are muted ink, never blue | STATES-1, `741e56f`, `d809f0d` | `web/src/styles/tokens.css` (`--q-figure-accent`, `--q-guide-nonprint`), `web/src/styles/previewHighlights.test.ts` |
| A spotlight or tutorial ring takes the shape of its target (the target's corner radii plus the ring inset); it never clips a corner | TUT-2, `6ba2605` | `web/src/features/tutorial/TutorialRing.tsx` |
| A review that rewrites text (Smart Typography, Find & Replace) offers one Now / After switch in the Text view header; After shows the replacement in place | TYPO-2, `1045101` | `web/src/features/canvas/TextEditView.tsx`, `web/src/features/canvas/InlineRuns.tsx` |
| A number field steps with the plain wheel only after the mouse pointer has travelled at least 3px over it and then rested, with no wheel and no scroll since, so scrolling a dialog never changes a value in passing; Ctrl+wheel steps at once | FIELDS-2, `3a640ae`, `19633af`, `ce747c0` | `web/src/ui/scroll.ts`, `web/src/ui/QNumberInput.tsx` |
| A notice sits bottom centre and is tinted by its tone, on every surface; with a dialog open it centres in that dialog's band | SMALL-1, `6333efa` | `web/src/ui/QPrimitives.tsx`, `web/src/ui/overlays.module.css` |
| A selected row is a tint with an edge, the same everywhere (tree, book folders, volume cards, options rails, tutorial lists); no bar, no fading gradient | STATES-3, `e24eac1` | `web/src/styles/tokens.css` (`--q-selected-bg`, `--q-selected-edge`) |
| A colour choice is a row of discs with the name of the picked one, through `QSwatchPicker`; the plus disc picks a custom colour | FIELDS-3, `499e6c1` | `web/src/ui/QSwatchPicker.tsx` |
| Focus is one rule: a 2px accent ring at 2px offset on controls (drawn inside in rows and toolbars), and the quiet field treatment on text, select and number fields. No glow, no halo. It stays visible on a checked or filled control | STATES-2, `9fb6870` | `web/src/styles/tokens.css` (focus tokens, `--q-focus-shadow-field`), `web/e2e/15-focus-rings.spec.ts` |

## Standing design principles

- Paper first: the theme is the room around the paper; dark is a range and never hides the
  paper; the workspace stays plain and still.
- Welcoming, not blunt: hobbyist audience; soft, slightly thicker icons; small gradients only
  where they have a job.
- One rule, every surface: a pick applies everywhere and is defined once.
- Previews are diagrams: readable schematics with bold labels, not realistic tiny type.
- Direct manipulation over sliders for spatial edits.
- UI copy is optimal, not minimal: short, and it still names the thing. Labels use hobby words; the
  trade term goes in the hover help, and Ctrl+K finds both. Every string costs a key in 5 locales.
- The Signatures diagram layout stays; only fix what is broken.
- The landing page says what, not how.

## The owner's picks

One row per finding that settled a design question. A letter is the candidate the owner chose on the board.

| Id | Finding | Decision |
|---|---|---|
| ROOM-1 | The accent filled the whole room; a constant room was too bland | D: a constant room with accent hairlines (`4e4b2a9`). Paper and workbench D later replaced the hairlines |
| STATES-1 | Preview highlights and guides ignored the chosen accent | Highlights use the figure accent (`741e56f`); fold, trim, margin and crop guides are ink (`d809f0d`) |
| STATES-2 | Focus disappeared on checked switches | E: quiet fields, and an accent ring on controls that stays visible on checked ones (`9fb6870`) |
| STATES-3 | The selected row's bar and fading gradient | F: a tint with an edge, one rule everywhere (`e24eac1`) |
| LANDING-1 | A small needless scroll on the landing page | C: gaps follow the window height; all 5 locales fit from about 900px tall (`30aacfe`) |
| LANDING-2 | The seam could not be dragged far enough | B: it travels 10 to 90% (`30aacfe`) |
| LANDING-3 | The spread preview showed depth | The book stays flat, rendered from the Studio (`0f0b672`) |
| TUT-1 | The goal and the value to pick were unclear | The goal is Bottom outer; the value to pick is in accent ink (`5260628`, `6ba2605`) |
| TUT-2 | The tutorial's focus teleported | The ring glides to the next target and pings on landing; reduced motion jumps with no ping (`6ba2605`) |
| TUT-3 | A step was hidden instead of docked | The guide stays docked and takes priority while it runs (`8d529fb`) |
| TUT-4 | Steps did not advance | A completed step advances by itself after about a second (`8d529fb`) |
| TUT-5 | "Nudge" was unclear and did something invisible | B: no magic actions. The user opens the page, sees, previews, applies. The name is "Tighten spacing" (`d0ee8ec`) |
| TUT-6 | Confetti and sounds were gone | Restored (`8d529fb`) |
| TUT-7 | The ring stood off some targets, and pinged once | C: it hugs the target, inside where crowded (`7e2c33a`). B: it pings again every 3 s while the step waits (`44674d8`) |
| TUT-8 | The browser's download pop-up hid the confetti | A, with one more step after the download that teaches search, so the celebration comes when the user is back (`5d2fd8c`, `ccf7ec9`) |
| TUT-9 | Preview for short trailing pages seemed to do nothing | C: Preview says what it does (`06eacae`) |
| FIELDS-1 | Closing a second dialog reset the first | The parent dialog stays mounted, with its section, scroll, focus and drafts (`60d3dd1`) |
| FIELDS-2 | Step number fields with the wheel without fighting the dialog's scroll | C: rest, then wheel. Ctrl+wheel steps at once (`3a640ae`) |
| FIELDS-3 | Ink and accent choices were shown poorly | B: discs with the name of the picked one (`499e6c1`) |
| FIELDS-4 | Custom colours had no picker | B: the plus disc opens the system colour picker; no hex box (`efd26ed`) |
| FIELDS-5 | The Signatures Map dropped an unfinished Impose Options entry | B: it asks "Discard / Keep editing". There is no Save, because every valid change already applies when the field is left (`4439e4b`) |
| FIELDS-6 | An error note pushed the next control away mid-click | E: the note comes after the click (`f09de57`) |
| TYPO-1 | Smart Typography rules were too small to read | B: the examples are chips in the book face (`1045101`) |
| TYPO-2 | The preview should show the text with the rule on | E: a Now / After switch, for Smart Typography and Find & Replace alike (`1045101`). Both opened on After (`a468933`); since the tutorial user run they open on Now. C: change marks are red and green (`1d97a4c`) |
| TYPO-3 | A paragraph's tools covered its first line | E: the tools stand in the right margin (`1d97a4c`). C: where two sets would overlap, only the one you point at is open (`9bcc6b1`) |
| ILLUS-1 | Illustrations settings were split into thin sections | C: two sections, Page and Image (`120e657`). E: the resolution warning is a badge on the preview (`3660e2c`). B: no Align icons, and on phones the strip carries the readout (`51df988`, `0dcfbb1`) |
| SETTINGS-1 | Studio Settings was split and narrow, and changed height | C: Appearance, Performance and Help, plus Advanced on Local Native (`61f9f6d`). D: one size, 800 × 560, for every section (`5afb2fc`) |
| SMALL-1 | Notices in the bottom-left corner felt hidden | D: bottom centre, tinted by tone (`6333efa`) |
| SMALL-2 | The Signatures Map had no icon | B: `Layers`, shared with the Sheets view because both show the same pages (`a370f1a`) |
| SMALL-3 | A notice over a dialog shrank the preview | B: it floats over the lower edge of the body and nothing moves (`d30ddc4`) |
| SMALL-5 | That notice could cover a control | C: it takes the footer row first (`4101964`) |
| SPLIT-1 | Split into Books let every book be open at once | B: one open book (`c167fd9`) |
| SPLIT-2 | Hovering the preview marked nothing | Hovering marks what a click there opens, on the preview only (`63ed647`) |
| SPLIT-3 | Suggest was small and out of place | D: a "Suggested split" row (`7e61c98`). Every button in an option row is 30 px (`d1ca9ba`) |
| SPLIT-5 | The Apply label was off centre | A button's label is centred even with a hidden spinner slot (`a7b152a`). B: where a label would be cut, the field takes the room (`0036140`). One-line ribbon labels sit 8 px high on purpose, so first lines share a baseline |
| SPLIT-6 | Moving a book's edge by a chapter | C: arrows on every row (`d17c9a7`) |
| BOOKOPT-1 | Some preview parts led to no field | Every preview part leads to a shown field, in every options dialog (`7d22d3f`) |
| BOOKOPT-2 | Nothing said the page was being redrawn after Close | The refresh shows the same busy signal as turning a page, after 220 ms so a quick one does not flash (`7cc92db`) |
| BOOKOPT-3 | A 1 mm gap between art and title printed much larger | C: a true gap, and old books tighten too (`ec9a4f9`) |

## Tutorial user run, December 2026

A new user ran the tutorial unaided in Brazilian Portuguese, and the owner decided what to change.
These hashes resolve on `main`.

| Id | Finding | Decision |
|---|---|---|
| RUN-1 | The ring's halo and ping were cut at panel edges | The ring keeps its look and nothing clips it; only the window edge may cut it (`956c9dd4`) |
| RUN-2 | The learner lost track of where to look | C: the page dims for 4 s as each step begins and after 9 s without input, never on Back (`084e3bef`, `e74bab91`) |
| RUN-3 | Smart Typography and the Craft Inspector were met without an introduction | C: one line under the title until the tool is first used (`8228446e`) |
| RUN-4 | No finish pop-up, and the horn startled | C: the card stays in the guide, with more confetti (`1b28aad3`). Keep exploring is the primary button (`09e48623`). The horn is off, not removed (`bfda1aa6`) |
| RUN-5 | The list showed tasks already done | Only the current task shows (`f3f27465`), and it names the ringed control (`9b931998`) |
| RUN-6 | Back left a finished step with no way to try it again | Back only navigates. A Repeat step button undoes and restarts a finished step; there is no automatic undo (`b29af87a`) |
| RUN-7 | Help inside open lists, one note per option | One generic help per field, and nothing in the open list (`d9930edf`) |
| RUN-8 | A preview mark stayed lit, or never came back after a choice | Marks follow the pointer over a field, switch or button, and end when it leaves (`786b5bcd`, `744c1caf`) |
| RUN-9 | Notices and page marks left before they were read | Reading time: 5 s, plus 50 ms for each letter past 40, up to 10 s; warnings 2 s more; page marks 5 s (`32eadd45`) |
| RUN-10 | Trade words in labels | Letter spacing and Line spacing replace Tracking and Leading (`dca4992d`, `2c6e3970`). Collation keeps its short trade word on the switch, with the plain words in its hover help and in Ctrl+K (`60c142d7`). Impose, Widows & Orphans, Drop Cap, Folio and Creep stay |

## Ribbon arrangement, December 2026

The owner compared ribbon arrangements on `/polish` and picked one per tab. These hashes resolve
on `main`.

| Id | Finding | Decision |
|---|---|---|
| RIB-1 | File had three separate download buttons for one action with different options | D: Start (Open File, Bookshelf, Tutorial), Save & Export (Save, Export), Book (Replace Source, Style Presets, Fonts & Ornaments, Close Book). One Export dialog offers the Quire book first, then Reading PDF, EPUB, Word, Markdown and Typst, as six cards of one size. An imported PDF can only be kept as a Quire book. No "several formats at once" (`000576af`, `8a53ac2e`) |
| RIB-2 | Structure and Edit | Unchanged |
| RIB-3 | Typeset asked for the page size first and the paper and fold last, on another tab | The Type group stays as it was (font over size, line spacing and indent) at every width. Page size and margins leave the ribbon for a Page & Paper dialog that asks in a binder's order: paper and fold, then page size (each marked fits, prints at N% or too big), then margins. "Page / & Paper" is two lines. Book Options keeps its other six sections (`146f1ffe`, `380ac3b0`, `db3f77da`) |
| RIB-4 | Impose mixed marks, printer and output in one group | B, the same for manuscripts and PDFs: Sheet, Printer (both sides over short or long edge), Signatures (Impose Options, Signatures Map), Print Output. Marks and Calibration live in Impose Options; Sheet layout says how the pages fit ("Your pages print at 94% on A4 folded once") (`7cfbd1c9`, `9db07f17`, `c710d32e`) |
| RIB-5 | Paper and fold now show in three places | It is one setting: Page & Paper, the Impose ribbon and Impose Options edit the same spec and read the same core numbers (`9c4b1a0b`) |
| RIB-6 | The ribbon arrows skipped the printer fields at 760 px | An arrow click brings the nearest cut-off control fully into view (`aefc11aa`) |
