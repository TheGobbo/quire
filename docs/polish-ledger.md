# Polish Ledger: Theme Slice 7

The board for the owner's live polish pass. One row per finding. The Polish Major keeps it
current; a general reads it before asking the owner anything.

States: `queued` → `working` → `candidates ready` → `owner picked` → `applied` → `verified` →
`landed`. A plain bug skips the two candidate states.

## How this pass works

- Visual decisions are compared inside the real app, never in a standalone copy: candidates go
  on the dev polish page (`/polish`) or the in-app variant switcher. See
  [web/src/dev/polish/README.md](../web/src/dev/polish/README.md).
- One general owns one topic and commits only its owned paths. The owner makes every design
  pick, talking to the general directly.
- Every question for the owner goes on the board as a topic with candidates, a design
  question asked in a thread included. The owner reads the board, not the threads.
- Every topic on the board has the same controls: Screen (Web wide 1366 × 768, Web tight
  1024 × 768, Phone 390 × 844), Accent (all six), Theme, and a Live app view that shows the
  real Studio in the frame with the candidate switched on. A topic cannot turn one off.
- A pick applies to every surface and is defined once, in the shared token or primitive that
  owns it. Settled picks are listed below so nobody asks twice.
- Shared production files are leased, one general at a time (see Leases). Building candidates
  needs no lease, because candidates live in the general's own polish files.
- Candidates are not committed. The topic files under `web/src/dev/polish/topics/` and any
  behaviour hook stay in the shared working tree on bizarro until the owner picks, so a
  `/polish?topic=...` address in this ledger opens on `http://bizarro:5173` only; a clean
  checkout shows an empty polish page.
- A general runs typecheck, unit tests, lint and the e2e specs of its own surface. The Major
  runs `make check`, the full e2e matrix and the review at each group gate, then pushes.

## Settled rules

Design picks that apply across surfaces. Add a line when the owner decides one.

| Rule | Decided in | Defined in |
|---|---|---|
| The room is constant: surfaces do not take the accent. The accent shows in hairlines only: `--q-border-subtle` leans to the accent for every reader, and dialogs and sheets wear a thin accent top edge | ROOM-1, `4e4b2a9` | `web/src/styles/tokens.css` (`--q-border-subtle`, `--q-overlay-edge`) |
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
- UI copy is terse; explanations go in hover tips; every string costs a key in 5 locales.
- The Signatures diagram layout stays; only fix what is broken.
- The landing page says what, not how.

## Findings

| Id | Finding (owner's words, short) | General | Owned paths | State | Decision |
|---|---|---|---|---|---|
| ROOM-1 | Room: Accent is too strong (default page looks pink all around); Room: Constant was too bland. Wanted: a constant room with small accent details | G-ROOM | `web/src/dev/polish/topics/room*`; lease: `web/src/styles/tokens.css`, `web/src/theme/accents.ts` | landed | D: constant room with accent hairlines (`4e4b2a9`) |
| STATES-1 | Preview highlights and guides do not follow the selected accent; hover over a preview shows a different focus colour | G-STATES | `web/src/dev/polish/topics/states-*`; lease: `web/src/ui/diagram/**`, `web/src/ui/*.module.css` | landed | hover and linked highlights use `--q-figure-accent` (`741e56f`); fold, trim, margin and crop guides are ink (`d809f0d`) |
| STATES-2 | Focus disappears on checked switches; compare live options for field and button focus and highlight | G-STATES | as STATES-1 | landed | E: quiet fields. A 2px accent ring at 2px offset on controls (inside in rows and toolbars, on-accent ink inside filled ribbon buttons), a quiet field treatment on text, select and number fields; visible on checked switches (`9fb6870`) |
| STATES-3 | Dislikes the sidebar Selected style (vertical bar and fading gradient) in the chapters list and the new dialogs | G-STATES | as STATES-1; lease: `web/src/ui/navigation.module.css`, `web/src/ui/options/options.module.css` | landed | F: tint with an edge, one rule for the tree, book folders, volume cards, options rails and the tutorial lists (`e24eac1`) |
| LANDING-1 | A small unneeded scroll remains although the page almost fits the screen | G-LANDING | `web/index.html`, `web/public/**`, `web/src/features/landing/**`, `web/src/i18n/landing/**`, `web/e2e/00-landing-seo.spec.ts` | landed | C: gaps follow the window height; all 5 locales fit from about 900px tall (`30aacfe`) |
| LANDING-2 | The drag split (seam) cannot be dragged far enough to the sides | G-LANDING | as LANDING-1 | landed | B: the seam travels 10 to 90% (`30aacfe`) |
| LANDING-3 | The spread preview shows simulated depth instead of the flat book decided earlier | G-LANDING | as LANDING-1 | landed | spread plate re-rendered flat from the Studio (`0f0b672`) |
| TUT-1 | Goal is "Bottom outer", not "Top outer"; highlight in the step text the value the user must pick | G-TUTORIAL | `web/src/features/tutorial/**`, `web/e2e/04-tutorial-spreads-guidance.spec.ts`, `web/src/dev/polish/topics/tutorial-*` | landed | goal is Bottom outer (`5260628`); the value to pick is in accent ink in the task, rows, pin and strip (`6ba2605`) |
| TUT-2 | The target focus teleports | G-TUTORIAL | as TUT-1 | landed | the ring glides to the next target and pings on landing; it takes the target's own corner radii; reduced motion jumps with no ping (`6ba2605`) |
| TUT-3 | Step 2 of 6 is hidden instead of docked; the tutorial should stay docked and take priority while it runs | G-TUTORIAL | as TUT-1 | landed | guide stays docked: rail beside Edit Review from 1121px, pinned above the inspector at every desktop width (`8d529fb`) |
| TUT-4 | Steps do not advance on their own when the user completes them | G-TUTORIAL | as TUT-1 | landed | a completed step advances by itself after about a second (`8d529fb`) |
| TUT-5 | "Nudge" is unclear and does an invisible action; no magic actions. The tutorial never has the user open the problem page | G-TUTORIAL | as TUT-1 | landed | Flow of step 4: B, see, preview, apply; the ring frames only "3 lines on p. 10", as the owner asked. Name: B, "Tighten spacing", in 5 locales; engine and client names unchanged (`d0ee8ec`). Left: the inspector summary still says "Dry-run:" beside Preview; it goes with TUT-9 |
| TUT-6 | The end-of-tutorial confetti and sounds were removed; restore them | G-TUTORIAL | as TUT-1 | landed | confetti and horn restored from history, same audio bytes (`8d529fb`) |
| TUT-7 | The tutorial ring looks strange on some targets: it stands off the button by a gap and cuts across what is below (the Impose ribbon tab); it could hug the target. The ping could repeat while the step waits instead of playing once | G-TUTORIAL | as TUT-1 | candidates ready | two decisions on the board, waiting for the owner: the ring's fit at `/polish?topic=tutorial-ring-fit` (4 options) and the ping's rhythm at `/polish?topic=tutorial-ring-ping` (4 options). Worst cases today: the Impose tab in step 5, the Inspector button in the screen corner and the Short Trailing Pages row in step 4 |
| TUT-8 | On the last tutorial step, "Download Anyway" opens the browser's download pop-up, which hides the confetti; it could wait until the Ctrl+K menu is closed | G-TUTORIAL | as TUT-1 | candidates ready | 4 options at `/polish?topic=tutorial-finish-timing`, waiting for the owner. Reproduced: Chromium's download bubble covers the top-right corner through the whole burst and gives the page no signal; Firefox opens the PDF in a new foreground tab, so the burst plays unseen. Native was read from the code, not run: it opens the default browser and downloads the same way |
| TUT-9 | In the Craft Inspector, Preview and apply for short trailing pages seem to do nothing; Preview changes only the list in the inspector, while the word promises a preview on the canvas | G-TUTORIAL | as TUT-1; `web/src/features/inspector/InspectorTrailingSection.tsx` | candidates ready | bug check done: Preview and Tighten spacing both work, but Preview answers only with one small line in the inspector and the canvas does not move, and after Apply the page count often stays the same. One gap fixed in `9841f45`: Apply at limits too small to fix anything changed nothing and gave no reason; it now says "None resolved at these limits.", as Preview does. What Preview shows: 4 options at `/polish?topic=tutorial-trailing-preview`, waiting for the owner |
| FIELDS-1 | Opening a dialog from a dialog and closing the second resets the first dialog's position | G-FIELDS | `web/src/dev/polish/topics/fields-*`; lease: `web/src/ui/options/**`, `web/src/ui/QOverlays.tsx`, `web/src/ui/QNumberInput.tsx`, `web/src/ui/inputs.module.css` | landed | a parent dialog stays mounted and suspended while its child is open, so section, view, scroll, focus and drafts are there on return (`60d3dd1`). Open with the owner: prompt before a hand-off that can close the stack (Signatures Map jump drops an invalid Impose draft, as on main) |
| FIELDS-2 | Scroll over number fields to step the value (Ctrl+wheel exists since `8ea606c`; a plain wheel would fight dialog scrolling) | G-FIELDS | as FIELDS-1 | landed | C: rest, then wheel. The plain wheel steps a number field once the pointer has rested on it; Ctrl+wheel still steps at once; the armed field shows a faint outer accent ring and a resize cursor (`3a640ae`) |
| FIELDS-3 | Ink and colour accents are shown poorly in Settings and Book Options → Accent ink; Custom has no colour picker | G-FIELDS | as FIELDS-1 | landed | B: discs + name through one shared `QSwatchPicker` (Settings accent, Book Options Accent ink, Kitchen Sink); the plus disc opens the system colour picker beside a hex box (`499e6c1`). Open with the owner: system or in-app picker, keep or drop the hex box |
| FIELDS-4 | The plus disc should open a colour picker (owner's note on the swatch pick) | G-FIELDS | as FIELDS-1 | landed | B: the plus disc opens the system colour picker and the hex box is gone (`efd26ed`). e2e spec 29 changed with it and was not run before the commit; the gate runs it |
| FIELDS-5 | Jumping from the Signatures Map to a signature drops an unfinished Impose Options entry without a word (found while fixing FIELDS-1) | G-FIELDS | as FIELDS-1 | landed | B: the Map asks "Discard / Keep editing" while a refused entry is open (`4439e4b`), through one shell seam: a field button's action gets the dialog's actions. The owner asked about Save: there is none because every valid change applies when the field is left; only a refused entry could be lost, and that now asks first |
| FIELDS-6 | A field's error note appears on blur and pushes the control below it down mid-click, so the click misses (found while applying FIELDS-5; seen with the Signatures Map button) | G-FIELDS | as FIELDS-1 | candidates ready | 5 options at `/polish?topic=fields-note`, waiting for the owner. The note is a per-feature span in Impose Options and Book Options, not a shared primitive; the worst cases are Impose › Custom signature schedule, Impose › Source page range and Book Options › TOC title |
| TYPO-1 | Smart typography rules are too small to read ("→" against curly quotes is barely visible) | G-TYPO | `web/src/features/editReview/**` (Edit → Smart Typography), `web/src/features/canvas/InlineRuns.tsx`, `.edHit*` rules in `TextEditView.module.css`, `EditTextMark` in `web/src/state/store/types.ts`, `web/src/dev/polish/topics/typo-*` | landed | B: rule examples as chips in the book face (`1045101`); visual only, no e2e |
| TYPO-2 | The chapter preview should show the text with the rule on, not as it is now | G-TYPO | as TYPO-1 | landed | E: a Now / After switch in the Text view header, for Smart Typography and Find & Replace review alike; After draws the replacement in place (`1045101`). Both reviews open on After (owner, 2026-12-12: "both on After then please"); Find & Replace changed to After in `a468933`. e2e in `f2f1a62`. The colour of the change mark: C, red / green (owner, 2026-12-12), in `1d97a4c` from the tokens the rule chips use. The general's own calls, for the owner to confirm: the red and green apply only while a review is open (Quick Find marks keep the accent), and a deletion stays red in After, where the specimen drew it green. Landed earlier: every change of the open chapter is marked (`dfc0e2e`) |
| TYPO-3 | In Text view with a review open, at window widths up to 1366 the tools rail of the hovered paragraph covers the right 57 to 59px of its first line, and a mark under it cannot be clicked (found at Gate 2; the same on `origin/main`) | G-TYPO | as TYPO-1; `.msBlock`/`.msTools` rules in `TextEditView.module.css` for candidates | landed | E: margin rail, no strip (`1d97a4c`). The tools stand in the right margin on compact panes and cover no first line at 1366, 1280 and 1024; spec 06 clicks a mark for real again. Open on the board, waiting for the owner (found at Gate 3): the columns of two adjacent one-line blocks that both hold their tools open cover each other, 4 options at `/polish?topic=typo-rail-stack` |
| ILLUS-1 | Layout, Crop and Tone hold very few settings each; the fixed Width and Resolution strip feels out of place | G-ILLUS | `web/src/features/illustrations/**`, `web/src/dev/polish/topics/illus-*` | landed | C: two sections, Page and Image, replace Layout, Crop and Tone (`120e657`). Where the print resolution notice sits, so its arrival moves nothing: E, a warning badge on the preview's corner with the advice as its tip (`3660e2c`); the unused `sideBottom` slot went in `d6a6c7d` and `3a24781`. Open on the board, waiting for the owner: on Phone the DPI shows twice, 3 options at `/polish?topic=illus-phone-dpi`. Found on the way and fixed: any permanent list on screen silenced every hover tip (`1e7561a`) |
| SETTINGS-1 | Studio Settings is too split and very narrow; merge into larger categories, fixed dialog size with no height change between sections | G-SETTINGS | Studio Settings feature files, `web/src/dev/polish/topics/settings-*`; lease: `web/src/ui/options/**` if the fixed size belongs to the shell | landed | C: Appearance · Performance · Help; native adds Advanced, as the candidate showed (`61f9f6d`, e2e ids in `1219629`). D: one compact size, 800 × 560, on every section, for Studio Settings only, through an optional `fixedSize: 'compact'` on the options dialog config (`5afb2fc`). Not run on the native runtime, where the Advanced tab lives |
| SMALL-1 | The notification in the bottom-left corner feels hidden | G-SMALL | `web/src/dev/polish/topics/small-*`; lease when applying: `web/src/ui/QPrimitives.tsx`, `web/src/ui/overlays.module.css` | landed | D: bottom centre, louder. Notices sit bottom centre, tinted by their tone, and centre in a dialog's band when one is open (`6333efa`) |
| SMALL-2 | The Signatures Map is missing its icon | G-SMALL | Signatures Map feature files; lease: `web/src/ui/icons.tsx` | landed | the Impose ribbon's Signatures Map button is the only ribbon command with an empty glyph slot (`0577eeb` removed `Layers`, which already means the Sheets view). B: `Layers` back (owner, 2026-12-12: sheets are the pages of signatures and the map shows the same pages, so the two can share a glyph), in `a370f1a` |
| SMALL-3 | A notice over an open dialog makes the dialog body give up height, so a flex-fill preview shrinks while it shows (the `TODO.md` toast dock trade-off; the owner asked that arriving messages not push content around) | G-SMALL | as SMALL-1 | landed | B: a notice floats over the lower edge of the dialog body, just above the action row, and nothing in the dialog moves (`d30ddc4`). The cost: it covers that strip (about 42 px on a phone) for 4.5 s, 7 s for errors, or until dismissed; spec 18 states it |
| SMALL-5 | With the notice over the body edge, it covers a control at that edge until it leaves (the preview zoom pill in Illustrations, a Split Books row on a phone) | G-SMALL | as SMALL-1 | candidates ready | 4 options at `/polish?topic=small-notice-cover`, waiting for the owner. Where a notice lands on a control today: the Illustrations zoom pill (1366 and 1024), the Book Options preview (1366); on a phone, Smart Typography cards, Split Books rows and Book Options rows |
| SMALL-4 | Local Native Studio asks for `/fonts/*` and gets 404 (on `origin/main` before this pass) | G-SMALL | `crates/quire-cli/build.rs`, `src/assets/system_fonts.rs`, `src/assets/mod.rs`, `tests/native_ui_fonts.rs` | landed | the native binary serves every file under `fonts/` (`68b266e`; release binary 51,806,488 to 52,094,936 bytes, +288 KB; nothing limits the native binary's size, the WASM budget is untouched): the woff2 faces from `web/dist`, the four Liberation Serif faces from the copy the engine already embeds, so those bytes are in the binary once. A test fails when `fonts.css` names a face the build leaves out |
| SPLIT-1 | Split into Books lets every book be expanded at once; perhaps one at a time. Was it tested on large books, and does it hold at 3,000 chapters and more | G-SPLIT | `web/src/features/splits/**`, `web/e2e/26-chapter-boundaries-and-structure-decision.spec.ts`, `web/src/dev/polish/topics/split-*` | candidates ready | measured on a 3,000-chapter EPUB and fixed in `63ed647`: the dialog reads the full tree into its own state, so the Studio tree keeps its window (first open 2,199 to 306 ms, document 52,804 to 2,487 nodes); the bar merges chapters under 5 px (3,034 to 35 nodes); the legal-position scan is one pass. The list was already windowed. Before this, large books were tested in the core only (3,000 chapters) and in e2e up to 230. One book open at a time: 3 options at `/polish?topic=split-one-book`, waiting for the owner |
| SPLIT-2 | Hovering a chapter in the list highlights it on the book preview, but hovering the preview highlights nothing, although a click there leads to the chapter | G-SPLIT | as SPLIT-1 | landed | hovering the bar marks the book, and the chapter where chapters are wide enough to point at, that a click there opens (`63ed647`); the list row does not light up from the bar, as the owner wrote "only on the preview" |
| SPLIT-3 | The Suggest button does not sit at the side, as the norm is | G-SPLIT | as SPLIT-1 | candidates ready | 4 options at `/polish?topic=split-suggest`, waiting for the owner |
| SPLIT-4 | The book split icon is off its line | G-SPLIT | as SPLIT-1 | landed | the diamond sat 3 px off its handle line; in-place splits now draw at the centre of the handle gap (`63ed647`) |
| SPLIT-5 | The Apply button's label is not centred. Why, and is it so anywhere else in the app | G-ALIGN | `web/src/dev/polish/topics/align-*`, `web/src/ui/layoutAudit.ts` and its test; lease: `web/src/ui/QButton.tsx`, `web/src/ui/buttons.module.css` | landed | cause: the button keeps an invisible slot for its busy spinner before the word, so the word sat 10.5 px right of centre; the slot now has an equal twin after the word (`a7b152a`). `auditLayout().offCentreControls` lists any button, tab or menu item whose content is more than 1 px off centre, and spec 19 asserts it empty (`430a013`). The sweep (1366, 1024, 390; en and de) found the same cause in the Kitchen Sink and the inspector's override Apply, a wrapped de label in Settings › Help on a phone (follow-up: shorter copy) and a clipped segmented label in Illustrations in de (follow-up). Left as designed: one-line ribbon labels sit 8 px above centre so first lines share a baseline |
| SPLIT-6 | Perhaps an icon on Book Edges to move a chapter up or down, to change where a book starts or ends in a large EPUB with several books | G-SPLIT | as SPLIT-1 | candidates ready | 4 options at `/polish?topic=split-edges`, waiting for the owner |
| PERF-1 | The Studio's chapter tree is not windowed: with a 3,000-chapter book, opening Split into Books loads the whole tree and the document goes from about 2,100 to about 52,800 nodes and stays there (found while measuring SPLIT-1; on `origin/main` before this pass) | G-PERF | `web/src/components/LeftPane.tsx` and its tree files; lease: `web/src/ui/QTree.tsx`, `web/src/ui/QWindowedList.tsx` | assigned | measure at 3,000 and 6,000 chapters, window the tree, leave a ratchet |
| BOOKOPT-1 | Clicking some parts of the Book Options preview (page number, running heads) does not highlight their fields | G-BOOKOPT | `web/src/features/bookOptions/**` except the field error note, `web/e2e/29-book-options-chapter-craft.spec.ts`, `web/src/dev/polish/topics/bookopt-*` | assigned | |
| BOOKOPT-2 | After changing values in Book Options and closing, the page takes a while to change and nothing says it is working | G-BOOKOPT | as BOOKOPT-1 | assigned | |
| BOOKOPT-3 | A 1 mm gap between art and title looks much larger than 1 mm on the preview | G-BOOKOPT | as BOOKOPT-1 | in progress | measured: the engine prints the setting plus a fixed extra, so 1 mm prints 3.7 mm with the art above the title and 7.7 mm with it below (PDF and canvas agree; the dialog preview is a diagram and keeps the order). Cause in `crates/quire-core/src/typeset/markup/mod.rs`: art, gap and title are separate paragraphs, each adding paragraph spacing and line edges. A true gap changes what existing books print, so the owner decides: candidates with real prints go on the board as `bookopt-art-gap` |

## Generals

The first two batches ran at most 5 generals at once. From the third batch the owner allows more, as long as not all are active together (2026-12-12). A general waiting for the owner's pick is not working.

| General | Thread | Topic | Wave |
|---|---|---|---|
| G-LANDING | Polish · Landing | Public landing | 1 (landed; open for follow-up notes) |
| G-TUTORIAL | Polish · Tutorial | Tutorial | 1 (running) |
| G-ROOM | Polish · Room accent | Room accent atmosphere | 1 (landed; open for follow-up notes) |
| G-STATES | Polish · Focus and selection states | Focus, selection, preview highlights | 1 (landed; open for follow-up notes) |
| G-FIELDS | Polish · Dialogs and fields | Dialog behaviour and inputs | 1 (running) |
| G-TYPO | Polish · Smart typography | Smart typography (Edit → Smart Typography, not Book Options) | 2 (running) |
| G-ILLUS | Polish · Illustration settings | Illustration settings layout | 2 (running) |
| G-SMALL | Polish · Notifications and small fixes | Notification placement, Signatures Map icon | 2 (running) |
| G-SETTINGS | Polish · Studio Settings | Studio Settings | 2 (landed; open for follow-up notes) |
| G-SPLIT | Polish · Split into Books | Split into Books dialog | 3 (running) |
| G-BOOKOPT | Polish · Book Options | Book Options dialog and preview | 3 (running) |
| G-ALIGN | Polish · Alignment audit | Off-centre labels and glyphs, app-wide | 3 (running) |
| G-PERF | Polish · Large books | The chapter tree at 3,000 chapters and more | 3 (running) |

## Leases

Shared production files: `web/src/styles/tokens.css`, `web/src/theme/accents.ts`,
`web/src/ui/**`, and the locale catalogs in `web/src/i18n/locales/`. A general asks the Major
for a lease before editing one, and reports when it is released.

| File or folder | Held by | Since | For |
|---|---|---|---|
| `web/src/ui/options/useOptionsState.ts`, `QOptionsDialog.tsx`, `QOptionsSheet.tsx`, `QOptionsField.tsx`, `options.module.css` | G-BOOKOPT | 2026-12-12 | a preview click must reach a field that is shown, and the row it jumps to must show it, in every options dialog |
| `web/src/ui/QTree.tsx`, `web/src/ui/QWindowedList.tsx`, `web/src/components/LeftPane.tsx` | G-PERF | 2026-12-12 | windowing the chapter tree |
| `web/src/ui/layoutAudit.ts`, `web/src/i18n/locales/*.json` | G-ALIGN | 2026-12-12 | the audit also sees a label cut with an ellipsis; shorter Settings › Help label where it wraps on a phone |
| `web/e2e/12-close-coupling-sheets.spec.ts`, `web/e2e/helpers.ts` | G-PERF | 2026-12-12 | tests that reach a far tree row scroll it into view |
| `web/src/features/splits/**` (own path) | G-SPLIT | 2026-12-12 | behaviour candidates for the three Split into Books decisions: temporary reads through `splitsPolish.tsx`, working tree only |
| `web/src/features/tutorial/**` (own path) | G-TUTORIAL | 2026-12-12 | behaviour candidates for the ring and the celebration: temporary `data-polish-tutorial-ring-*` reads in `ringPolish.ts` and `data-polish-tutorial-finish-timing` in `finishPolish.ts`, working tree only |
| `web/src/features/illustrations/**` (own path) | G-ILLUS | 2026-12-12 | behaviour candidates for the phone DPI readout: temporary `data-polish-illus-phone-dpi` read, working tree only |
| `web/src/ui/QPrimitives.tsx` | G-SMALL | 2026-12-12 | behaviour candidates for what a notice may cover: temporary `data-polish-small-notice-cover` read, working tree only |

## Gates

| Group | Topics | `make check` | e2e | Review | `origin/main` |
|---|---|---|---|---|---|
| Bootstrap | harness, docs (`ff65c07`) | web checks pass | not needed (dev only) | with Gate 1 | with Gate 1 |
| Gate 1 | Landing, Room, focus and selection states, tutorial fixes and picks, dialog return, swatches, Text view marks | pass at `7beed12` on a clean export (Rust, typecheck, 1000 unit tests, lint) | full matrix at `c2d77b7`: browser 210 pass, 6 fail; native 192 pass, 5 fail (native test binary with the fonts embedded, export only). Ten are failures `origin/main` has too (see below; two of the native ribbon ones were compared on the browser runtime only). The eleventh was a race in the tutorial walk test, fixed in `7beed12`; specs 04 and 18 then passed three times over on both runtimes (132 of 132) | read-only review at `85ab304`: 0 High, 1 Medium, 9 Low, all fixed (`587f5d5`, `62fb8bc`, `16ebc57`, `2adc6bc`, `266dc27`, `63009c0`). The fix commits were not reviewed again | fast-forwarded on 2026-12-12, gated at `7beed12` |
| Gate 2 | Second batch of picks: wheel on number fields, notice placement, Studio Settings categories and size, Illustrations sections, Smart typography chips and the Now / After view | pass at `1fa8fa0` on a clean export (Rust, typecheck, 1023 unit tests, lint) | full matrix at `1fa8fa0`: browser 214 pass, 5 fail; native 197 pass, 4 fail (native test binary with the fonts embedded, export only). The nine are the ribbon overflow at 1024x768 on both runtimes and the bulk initials upload, which `origin/main` has too (see below). Earlier matrices at `d0688ca` and `13ef8df` showed the same plus the Short Trailing Pages race, fixed in `1fa8fa0` | first review at `d0688ca`: 1 High, 2 Medium, 9 Low. Second review of `d0688ca..13ef8df`: 0 High, 1 Medium, 7 Low. All fixed (`19633af`, `d2aba72`, `9ec100b`, `6541308`, `1af2c90`, `ce747c0`, `47ec5ad`, `1fa8fa0`) except three left on purpose: title changes in the After view, the `sideBottom` slot (ILLUS-1), and one dispatched click in spec 06 until TYPO-3 lands. The last three fix commits were not reviewed again | fast-forwarded on 2026-12-12, gated at `1fa8fa0` |
| Gate 3 | Third batch of picks: custom colour picker, Signatures Map prompt and icon, review mark colours and margin rail, resolution badge, tutorial step 4 and the name Tighten spacing, notice over the dialog body, native fonts, hover tips, the board's fixed controls | first run at `868b855` on a clean export: `make check-rust` fails, the native fonts commit (`68b266e`) does not compile without `web/dist` (unused imports); with G-SMALL. The web half did not run | first matrix at `868b855`: 410 pass, 10 fail. Nine are on `origin/main` too (bulk initials; ribbon overflow at 1024x768 on both runtimes). The tenth is new, native only: `08:741`, an import notice over the Assets dialog at audit time, from the notice pick; with G-SMALL | read-only review of `origin/main..868b855`: 0 High, 4 Medium, 3 Low, with their generals: step 4 cannot finish when Tighten spacing is clicked first (G-TUTORIAL; fixed in `a91079e`, the skipped rows stay unticked), expanded controls lost their tips (G-ILLUS; fixed in `7d43380` with tests in spec 11, and the per-move page search is gone: about 4 ms to 0.003 ms per pointer event at 52,000 nodes; `504f174` puts the badge tip above the badge; the tutorial step button names its list while open in `942efbf`), stacked tool columns cover each other on compact Text panes (G-TYPO; confirmed, every fix costs something visible, so it waits for the owner at `typo-rail-stack`), the notice has no test of its invariant (G-SMALL), a stale guard and a pass-through test on the Map prompt (G-FIELDS; fixed in `ee994c5`, and the test file's deletion rode in the ledger commit `d8e3d00` by mistake of the Major, who committed a shared index without a pathspec) | pending |

### Failing on `origin/main` before this pass

Found at Gate 1 by running the same tests on a clean export of `origin/main` (`ec5cb73`) on
bizarro. None comes from a polish commit.

| What | Where | State |
|---|---|---|
| Local Native Studio asks for `/fonts/*` and gets 404: `web/src/styles/fonts.css` loads the self-hosted faces (since `eec6fac`) but `crates/quire-cli/build.rs` leaves `fonts/` out of the binary. Every native e2e test fails on the console error | `crates/quire-cli/build.rs`, `web/src/styles/fonts.css` | fixed in `68b266e` (SMALL-4): the binary serves the fonts. The gate no longer patches its test binary |
| `ribbon-panel-file` scrolls sideways at 1024x768 with a dialog open | `e2e/21-manuscript-bridges.spec.ts:390`, `:561`, `25-export-manuscript.spec.ts:213`, `27-browser-shelf-and-recovery.spec.ts:353` (de light); both runtimes | already listed in `TODO.md` (Theme Refresh Slice 5 follow-ups) |
| Bulk A to Z initials: the Assets dialog still says "None added yet" after the upload | `e2e/06-craft-editors.spec.ts:27` | not looked into |
| Short Trailing Pages: Test Print read at 767px in a 760px window. A race in the test: the first read straight after the resize is 767 and the layout settles to 720.5 within about 0.1 s. Fixed in `1fa8fa0` with a retrying read | `e2e/06-craft-editors.spec.ts`, "Short Trailing Pages preview breakdown" | fixed on this branch |
| `InlineRuns.test.tsx` never runs: the Vitest `include` takes `src/**/*.test.ts` and `src/ui/options/*.test.tsx` only | `web/vitest.config.ts`, `web/src/features/canvas/InlineRuns.test.tsx` | not looked into |
