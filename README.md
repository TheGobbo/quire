# Quire

**From file to imposition.** Quire typesets a book and imposes it into Folio, Quarto, Octavo, or
Sextodecimo signatures: a duplex PDF ready to print, fold, and sew. It reads EPUB, DOCX, Markdown,
plain text, and HTML, and imposes a pre-typeset PDF as it is. It runs entirely on your own machine,
in the browser or as a desktop app.

**[Open Studio](https://bookbinder.party/studio)** ·
**[Download](https://bookbinder.party/download)** ·
**[Try the Tutorial](https://bookbinder.party/studio?tutorial=1)** ·
**[Overview](https://bookbinder.party/)**

![Pages 2 and 3 of The Canterville Ghost, typeset by Quire, with running heads and page numbers](web/public/screenshots/typeset-spread.webp)

## Run it

Double-click `quire`, or run it from a terminal:

```bash
quire                                                  # start the Studio and open it in your browser
quire serve --open --port 7420                         # Studio and Streamable HTTP MCP at /mcp
quire mcp-config --port 7420                           # print MCP setup snippets for Claude Code and JSON clients
quire mcp                                              # MCP server over stdio
quire calibrate --out calibration-a4.pdf               # one A4 duplex sheet to check printer alignment
```

`quire serve` listens on loopback only. To reach it from another device, use an SSH tunnel or
`adb reverse` ([`DA-08`](FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors)).

### First run (unsigned binaries)

- **macOS:** open `Quire.app` once, then allow it under **System Settings -> Privacy & Security -> Open Anyway**.
- **Windows:** if SmartScreen prompts on `quire.exe`, click **More info -> Run anyway**. `SHA256SUMS.txt` lists the checksums.
- **Linux:** extract the tarball and run `./quire` (glibc 2.39+, Ubuntu 24.04 or newer). The tarball includes `quire.desktop` and `quire.svg` for your app menu.

On a Mac, choose the build for your chip: **About This Mac** shows an Apple chip or an Intel
processor. Mac browsers do not report the chip, so the Download page lists Apple Silicon first.

### Updates

The desktop app looks for a new release at most once a day, when it starts, and shows a notice if
there is one. To stop this, turn off **Check for updates automatically** in Settings. **Check for
Updates**, in Settings and on the Download page, looks right away. In the browser, the Download page
reads the site's release list when you open it, to show the current download links.

## Save and reopen a book

Choose **File > Save** or press **Ctrl+S** (**Cmd+S** on Mac) in the book or ribbon.
The shortcut is inactive in dialogs and in other tools’ text fields, such as Find.
In Text, Save first applies the paragraph you’re editing. Use **Apply** or
**Ctrl/Cmd+Enter** to apply just that paragraph.
If other drafts remain or a paragraph needs correction, choose **Review drafts**.

- **Browser Mode** automatically saves applied changes in this browser. Save confirms the latest
  copy in Browser Storage. Clearing site data can remove these books.
- **Local Native** saves to the Local Bookshelf on this computer. An unsaved recovery draft
  is temporary. Use **File > Bookshelf** to label a checkpoint. Quire keeps up to eight
  labelled checkpoints per book. Saving identical content under the same label reuses its
  checkpoint. A ninth labelled checkpoint replaces the oldest one. Automatic backups use
  the remaining slots, with room for one backup even when all eight labels are in use.
  If you restore a checkpoint and save, you can still reopen the version you replaced.

Reopen saved books from the start screen or Bookshelf. **File > Export > Quire book** makes a
portable backup of the applied changes. It leaves the bookshelf and recovery draft unchanged.
If the book changed in another tab, download your copy before discarding any edits.

Browser Mode keeps books in one browser profile for one site address. Another browser,
profile, or address does not see them. To move a book there or into the desktop app, download
its `.quire` and open that file.

Open the Studio once while online. The browser then stores it in the background, and the
Studio reopens offline in that browser. The Download page needs a connection to list releases.

## What Quire is not

Quire follows the [No AI Slop Manifesto](https://www.slopmanifesto.com/). The reasons for each
line are in [FOUNDATION.md](FOUNDATION.md#6-deliberate-tradeoffs--decision-anchors) (`DA-09`).

- **Not a cloud service.** Local-first and single-user.
- **Not a word processor or photo editor.** Write and draw elsewhere; Quire cleans up a manuscript for print.
- **Not a DTP or HTML/CSS-to-PDF engine.** No CSS floats, fixed-layout comics, or MathML. Design custom spreads elsewhere and impose the PDF.
- **Not a prepress RIP or printer driver.** No PDF/X-4, spot colors, or CUPS/IPP.
- **Not a cover, case, or non-folded binding tool.** Sewn folded signatures only.
- **Not a font or clipart pack.** A few open-source book fonts; bring your own fonts and art.
- **No telemetry or silent installs.** The desktop app checks `https://bookbinder.party/release.json` at most once a day on startup (opt out in Settings) and never downloads or installs updates automatically.
- **Browser Mode is not for very large books.** Use the desktop app for 3,000+ chapters.

Known limit: Bengali and Thai print correctly, but copying or searching that text in a PDF can give
doubled or missing letters. The cause is in Typst ([issue 4225](https://github.com/typst/typst/issues/4225)).

## Build from source

You need Rust (pinned by `rust-toolchain.toml`), Node.js, pnpm, `wasm-bindgen-cli`, and
`binaryen`. [CONTRIBUTING.md](.github/CONTRIBUTING.md#setup) lists the versions and how to
install them.

```bash
make build   # WASM, Studio UI (web/dist), and the release binary (target/release/quire)
make check   # Rust and web checks
make help    # every target
```

## Documentation & Contributing

- [FOUNDATION.md](FOUNDATION.md): what Quire is and why, architecture, versioning, and decision anchors.
- [CONTRIBUTING.md](.github/CONTRIBUTING.md): setup, make targets, contract changes, debugging, and scope.
- [AGENTS.md](AGENTS.md): rules for coding and QA agents.
- [docs/BINDING_STRUCTURES.md](docs/BINDING_STRUCTURES.md): hand-binding structures and the Quire settings for each.
- [TODO.md](TODO.md): work that is still needed.
- [docs/IDEAS.md](docs/IDEAS.md): possible features, not promised.
- [CHANGELOG.md](CHANGELOG.md): what changed in each release.
- [SECURITY.md](SECURITY.md): how to report a vulnerability, and what Quire protects.

## Inspiration & Thanks

Quire was inspired by how cumbersome and varied existing EPUB-to-imposition workflows and
tutorials were. Special thanks to:

- [Bookbinder-JS](https://github.com/momijizukamori/bookbinder-js): browser-based bookbinding imposition
- [Four Keys Book Arts](https://www.youtube.com/watch?v=Aump7R8eVyk): EPUB bookbinding tutorial
- [Bitter Melon Bindery](https://www.youtube.com/watch?v=Pd3rSTje5Cs): EPUB bookbinding tutorial
- [MatthewsBindery](https://www.youtube.com/watch?v=sx-k85GNWa8): EPUB bookbinding tutorial
- [Das Bookbinding](https://youtu.be/EGuED0m51lc): Imposition tutorial

## Development

Quire is designed and directed by hand, with AI-assisted engineering and multi-model review, and
checked by automated Rust tests, Verus proofs of the imposition math, and Playwright tests that run
against both the browser and the desktop app.

## License

Quire is released under the [MIT License](LICENSE). Third-party license notices and MPL-2.0 source
availability for bundled dependencies (including `spellbook`) are listed in
[THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
