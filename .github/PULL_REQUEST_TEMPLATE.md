## What and why



## Checklist

- [ ] **Scope:** the change fits the Manifesto and FOUNDATION.md, with nothing extra.
- [ ] **Single source of truth:** domain logic stays in `quire-core`; contract changes ran `make ts-bindings`.
- [ ] **Sibling sweep:** sibling dialogs, store slices, or MCP tools were checked for the same problem.
- [ ] **Parity:** behaves the same in Browser WASM and Local Native.
- [ ] **UI diffs:** checked across shipped locales (`en`, `pt-BR`, `es`, `fr`, `de`) and in Light and Dark.
- [ ] **Proof:** an invariant test, or screenshots for visual changes.
