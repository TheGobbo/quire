.DEFAULT_GOAL := help

DEV ?= 0
VERUS ?= verus
CARGO_PROFILE_FLAG := $(if $(filter 1 true yes,$(DEV)),,--release)
BIN := target/$(if $(filter 1 true yes,$(DEV)),debug,release)/quire
ARGS ?=
VERSION ?=
DAYS ?= 7

.PHONY: help list install wasm front back native build all dev serve serve-web dev-web ts-bindings verify-imposition check check-rust check-web check-scripts audit prune-target bench e2e e2e-smoke e2e-record report release

help: ## Show available build, serve, and test targets
	@awk 'BEGIN {FS = ":.*##"; printf "\n\033[1mQuire Makefile\033[0m\n\n"} \
		/^[a-zA-Z0-9_-]+:.*?##/ { printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2 } \
		END { printf "\nOptions:\n  DEV=1          Use debug Rust build (target/debug/quire) instead of --release\n  ARGS=\"...\"     Extra flags for quire serve (e.g. ARGS=\"--port 7420 --verbose\") or make bench (e.g. ARGS=\"--core\")\n  VERSION=...    Release version YYYY.MM.DD[.N] for make release (default: today, UTC)\n  DAYS=...       Age threshold in days for make prune-target (default: 7)\n  PUSH=1         Push main and the tag to origin after make release\n  DRY_RUN=1      Preview make release or make prune-target without changing anything\n  NO_CHECK=1     Skip make check during make release\n\n" }' $(MAKEFILE_LIST)

list: help ## Alias for help (list available make targets)

web/node_modules: web/pnpm-lock.yaml
	cd web && pnpm install --frozen-lockfile
	@touch web/node_modules

install: ## Install frontend dependencies (pnpm --frozen-lockfile)
	cd web && pnpm install --frozen-lockfile

wasm: web/node_modules ## Build release quire-wasm into web/src/wasm-pkg (fails above the 24.50 MiB size budget)
	cd web && pnpm build:wasm

front: web/node_modules ## Build Studio Web UI only (web/dist; fails above the first-visit transfer budget)
	cd web && pnpm build

back: ## Build native quire executable embedding current web/dist (DEV=1 for debug)
	cargo build $(CARGO_PROFILE_FLAG) -p quire-cli

native: front back ## Rebuild Studio UI + native executable (skips WASM)

build: wasm front back ## Full build: WASM + Studio UI + single-file native executable
	@echo ""
	@echo "Build complete:"
	@echo "  Browser PWA bundle: web/dist"
	@echo "  Native executable:  $(BIN)"

all: build ## Alias for build

dev: front ## Fast debug native build + serve on loopback (skips WASM and --release)
	cargo build -p quire-cli
	./target/debug/quire serve $(ARGS)

serve: ## Launch native quire server on loopback (DEV=1 for debug, ARGS="..." for flags)
	./$(BIN) serve $(ARGS)

serve-web: front ## Serve the Browser WASM web bundle (landing page, /studio, /download) on port 4173
	cd web && pnpm preview --host 0.0.0.0 --port 4173

dev-web: web/node_modules ## Run Vite dev server for Studio frontend
	cd web && pnpm dev

ts-bindings: ## Regenerate TypeScript contracts in web/src/client/generated/core.ts from quire-core
	QUIRE_UPDATE_TS_BINDINGS=1 cargo test --workspace --test suite --features quire-core/ts-rs,quire-core/schemars -- --exact ts_bindings::ts_bindings_are_up_to_date

verify-imposition: ## Prove Rust signature packing, fold tables and page mapping with Verus (see crates/quire-core/verification)
	"$(VERUS)" --edition=2024 --crate-type=lib --no-cheating crates/quire-core/verification/imposition.rs

check-rust: ## Run Rust fmt check, clippy (-D warnings), tests, TS contract check, and wasm32 typecheck (no release WASM build)
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets --features quire-core/ts-rs,quire-core/schemars -- -D warnings
	cargo test --workspace --features quire-core/ts-rs,quire-core/schemars
	cargo check --target wasm32-unknown-unknown -p quire-wasm

web/src/wasm-pkg/quire_wasm.d.ts:
	QUIRE_WASM_PROFILE=dev QUIRE_WASM_SKIP_OPT=1 node web/scripts/build-wasm.mjs

check-web: web/node_modules web/src/wasm-pkg/quire_wasm.d.ts ## Run TypeScript typecheck, Vitest unit tests, and ESLint (bootstraps dev WASM bindings if missing)
	cd web && pnpm typecheck && pnpm test:unit && pnpm lint

check-scripts: ## Run Node tests for repository maintenance scripts
	node --test scripts/*.test.mjs

check: check-rust check-web check-scripts ## Run all Rust, Web, and script checks (bootstraps dev WASM bindings if missing; CI also builds web/dist and gates the release WASM size)

audit: web/node_modules ## Check dependencies for security advisories and licenses (needs cargo-deny and the network; policy in deny.toml)
	cargo deny --locked check advisories licenses sources
	cd web && pnpm audit --prod
	cd web && pnpm audit --audit-level=high
	cd web && pnpm licenses list --prod --json | jq -e 'keys - ["Apache-2.0", "MIT"] | if . == [] then true else error("licenses to review: \(.)") end'

prune-target: ## Prune Cargo target caches unused for DAYS (default: 7; DRY_RUN=1 to preview; run with no active cargo build)
	node scripts/prune-target.mjs --days $(DAYS) $(if $(filter 1 true yes,$(DRY_RUN)),--dry-run)

bench: wasm front ## Time import, split, typeset, impose and Studio previews of a 3,000-chapter book against scripts/bench-baseline.json (ARGS="--core", "--studio", "--unlimited", "--update")
	cargo build --release -p quire-cli
	node scripts/bench.mjs $(ARGS)

e2e: wasm front ## Rebuild WASM + Studio UI + debug binary, then run the dual-runtime + Firefox/WebKit smoke Playwright E2E suite
	cargo build -p quire-cli
	cd web && pnpm test:e2e

e2e-smoke: wasm front ## Rebuild WASM + Studio UI + debug binary, then run the fast opposing-extreme @matrix-smoke Playwright subset
	cargo build -p quire-cli
	cd web && pnpm test:matrix-smoke

e2e-record: wasm front ## Same as e2e, with video recordings + HTML report
	cargo build -p quire-cli
	cd web && pnpm test:e2e:record

report: ## Open the latest Playwright HTML report (with recorded E2E videos)
	cd web && npx playwright show-report

release: ## Stamp the CalVer version, run checks, commit and tag (VERSION=, PUSH=1, DRY_RUN=1, NO_CHECK=1)
	node scripts/release.mjs $(VERSION) $(if $(filter 1 true yes,$(PUSH)),--push) $(if $(filter 1 true yes,$(DRY_RUN)),--dry-run) $(if $(filter 1 true yes,$(NO_CHECK)),--no-check)
