import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO_ROOT = path.resolve(SRC_DIR, '../..');

function walkFiles(dir: string, predicate: (fullPath: string, name: string) => boolean): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkFiles(full, predicate));
    } else if (entry.isFile() && predicate(full, entry.name)) {
      out.push(full);
    }
  }
  return out.sort();
}

function isProductionTs(fullPath: string, name: string): boolean {
  if (!/\.(?:ts|tsx)$/.test(name)) return false;
  if (/\.test\.(?:ts|tsx)$/.test(name)) return false;
  const rel = path.relative(SRC_DIR, fullPath).replaceAll('\\', '/');
  return !rel.startsWith('dev/') && !rel.startsWith('wasm-pkg/');
}

function stripTsComments(source: string): string {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:\\])\/\/[^\n]*/g, '$1');
}

describe('L3 CI, toolchain, and workflow contracts', () => {
  it('pins every external GitHub Action to a 40-hex commit SHA, locks cargo, and matches rust-toolchain.toml', () => {
    const toolchainToml = readFileSync(path.join(REPO_ROOT, 'rust-toolchain.toml'), 'utf8');
    const channelMatch = /^\s*channel\s*=\s*"([^"]+)"/m.exec(toolchainToml);
    expect(channelMatch, 'rust-toolchain.toml must pin an exact channel').not.toBeNull();
    const pinnedChannel = channelMatch![1];
    expect(pinnedChannel).toMatch(/^\d+\.\d+\.\d+$/);

    const workflowDir = path.join(REPO_ROOT, '.github/workflows');
    const workflowFiles = readdirSync(workflowDir)
      .filter((name) => /\.ya?ml$/.test(name))
      .sort()
      .map((name) => `.github/workflows/${name}`);
    expect(workflowFiles).toEqual([
      '.github/workflows/ci.yml',
      '.github/workflows/pages.yml',
      '.github/workflows/release.yml',
    ]);

    const unpinnedUses: string[] = [];
    const mismatchedToolchains: string[] = [];
    const unlockedCargo: string[] = [];

    for (const rel of workflowFiles) {
      const content = readFileSync(path.join(REPO_ROOT, rel), 'utf8');
      const lines = content.split('\n');
      for (let idx = 0; idx < lines.length; idx++) {
        const line = lines[idx];
        const usesMatch = /^\s*-?\s*uses:\s*([^\s#]+)/.exec(line);
        if (usesMatch) {
          const ref = usesMatch[1];
          if (!ref.startsWith('./') && !/@[0-9a-f]{40}$/.test(ref)) {
            unpinnedUses.push(`${rel}:${idx + 1}: ${ref}`);
          }
          if (ref.startsWith('dtolnay/rust-toolchain@')) {
            const windowText = lines.slice(idx + 1, idx + 8).join('\n');
            const tcMatch = /^\s*toolchain:\s*([^\s#]+)/m.exec(windowText);
            if (!tcMatch || tcMatch[1] !== pinnedChannel) {
              mismatchedToolchains.push(
                `${rel}:${idx + 1}: expected toolchain: ${pinnedChannel}, found ${tcMatch?.[1] ?? '<missing>'}`,
              );
            }
          }
        }
        const trimmed = line.trim();
        if (!trimmed.startsWith('#')) {
          // Join line continuations ending with `\` so multi-line cargo commands are checked intact.
          let joined = trimmed;
          let lookahead = idx;
          while (joined.endsWith('\\') && lookahead + 1 < lines.length) {
            lookahead += 1;
            joined = `${joined.slice(0, -1)} ${lines[lookahead].trim()}`;
          }
          const cargoMatch =
            /\bcargo\s+(?:\+[^\s]+\s+)?(clippy|test|check|build|install|run)\b(.*)$/.exec(joined);
          if (cargoMatch && !/\s--locked\b/.test(cargoMatch[2])) {
            unlockedCargo.push(`${rel}:${idx + 1}: ${joined}`);
          }
        }
      }
    }

    expect(unpinnedUses, 'external actions must be SHA-pinned').toEqual([]);
    expect(mismatchedToolchains, 'CI workflows must match rust-toolchain.toml').toEqual([]);
    expect(unlockedCargo, 'CI cargo commands must pass --locked').toEqual([]);

    const buildWasm = readFileSync(path.join(REPO_ROOT, 'web/scripts/build-wasm.mjs'), 'utf8');
    expect(buildWasm).toContain("'--locked'");
  });

  it('preserves DA-05 ci.yml triggers and enforces bounded Windows + macOS cross-OS Rust tests', () => {
    const ci = readFileSync(path.join(REPO_ROOT, '.github/workflows/ci.yml'), 'utf8');
    const onSection = ci.slice(ci.indexOf('\non:'), ci.indexOf('\nconcurrency:'));
    expect(onSection).toContain('pull_request:');
    expect(onSection).toContain('workflow_dispatch:');
    expect(onSection).toContain('workflow_call:');
    expect(onSection).not.toMatch(/^\s*push:/m);

    const crossStart = ci.indexOf('\n  rust-cross:');
    expect(crossStart).toBeGreaterThan(-1);
    const crossEnd = ci.indexOf('\n  web:', crossStart);
    const crossBlock = ci.slice(crossStart, crossEnd);
    expect(crossBlock).toMatch(/timeout-minutes:\s*\d+/);
    expect(crossBlock).toMatch(/os:\s*\[[^\]]*macos-\d+[^\]]*windows-latest[^\]]*\]/);
    expect(crossBlock).toContain('cargo test --locked --workspace --no-fail-fast');
    expect(ci).toContain('rust-toolchain.toml');
  });

  it('installs web packages everywhere with the one pnpm version that package.json pins', () => {
    const pkg = JSON.parse(readFileSync(path.join(REPO_ROOT, 'web/package.json'), 'utf8'));
    expect(pkg.packageManager).toMatch(/^pnpm@\d+\.\d+\.\d+$/);
    for (const rel of ['ci.yml', 'pages.yml', 'release.yml']) {
      const text = readFileSync(path.join(REPO_ROOT, '.github/workflows', rel), 'utf8');
      const steps = text.split(/^\s*- /m).filter((step) => step.startsWith('uses: pnpm/action-setup@'));
      expect(steps.length, rel).toBeGreaterThan(0);
      for (const step of steps) {
        expect(step, rel).toContain('package_json_file: web/package.json');
        expect(step, rel).not.toMatch(/^\s*version:/m);
      }
    }
  });
});

describe('L3 CommandPalette to Studio control parity', () => {
  it('targets only data-testid controls that exist in production Studio components', () => {
    const paletteSrc = readFileSync(
      path.join(SRC_DIR, 'features/panels/CommandPalette.tsx'),
      'utf8',
    );
    const targeted = new Set<string>();
    for (const m of paletteSrc.matchAll(/\[data-testid="([^"]+)"\]/g)) {
      targeted.add(m[1]);
    }
    expect(targeted.size).toBeGreaterThanOrEqual(25);

    const declared = new Set<string>();
    const prodFiles = walkFiles(SRC_DIR, isProductionTs);
    for (const file of prodFiles) {
      if (file.endsWith('CommandPalette.tsx')) continue;
      const src = readFileSync(file, 'utf8');
      for (const m of src.matchAll(
        /\b(?:data-testid|testId)\s*=\s*(?:"([^"]+)"|'([^']+)'|\{\s*(?:id\(\s*)?['"]([^'"]+)['"]\s*\)?\s*\})/g,
      )) {
        declared.add(m[1] ?? m[2] ?? m[3]);
      }
      for (const m of src.matchAll(/\b(?:testId|rowTestId|subTestId)\s*:\s*['"]([^'"]+)['"]/g)) {
        declared.add(m[1]);
      }
    }

    const missing = [...targeted].filter((id) => !declared.has(id)).sort();
    expect(missing, 'CommandPalette targets missing data-testid controls').toEqual([]);
  });
});

describe('L6 preview SVG token purity', () => {
  const NAMED_CSS_COLOR_RE =
    /^(?:white|black|red|blue|green|gray|grey|yellow|orange|purple|pink|cyan|magenta|silver|navy|teal|maroon|olive|lime|aqua|fuchsia|coral|crimson|gold|indigo|ivory|khaki|linen|beige|tan|brown)$/i;

  it('uses only theme CSS tokens in preview SVGs (no raw hex/rgb/hsl/oklch, named colors, or undefined vars)', () => {
    const tokensCss = readFileSync(path.join(SRC_DIR, 'styles/tokens.css'), 'utf8');
    const definedTokens = new Set([...tokensCss.matchAll(/(--q-[a-z0-9-]+)\s*:/g)].map((m) => m[1]));
    expect(definedTokens.size).toBeGreaterThan(40);

    const featureFiles = walkFiles(path.join(SRC_DIR, 'features'), isProductionTs);
    const svgFiles = featureFiles.filter((file) => {
      if (file.endsWith('ImposePreview.tsx')) return true;
      const src = readFileSync(file, 'utf8');
      return /<svg\b/.test(src);
    });
    expect(svgFiles.length).toBeGreaterThanOrEqual(5);

    const rawColorViolations: string[] = [];
    const literalAttrViolations: string[] = [];
    const namedColorViolations: string[] = [];
    const undefinedVarViolations: string[] = [];

    const allowedLiteralAttr = /^(?:none|transparent|currentColor|url\([^)]+\)|var\(--q-[a-z0-9-]+\))$/;

    for (const file of svgFiles) {
      const rel = path.relative(SRC_DIR, file).replaceAll('\\', '/');
      let src = stripTsComments(readFileSync(file, 'utf8'));

      // Explicitly allow only `markInk` in ImposePreview.tsx, which mirrors MarkTone PDF gray levels.
      if (rel === 'features/imposeFigures/ImposePreview.tsx') {
        src = src.replace(
          /export function markInk\([\s\S]*?return `rgb\(\$\{v\}, \$\{v\}, \$\{v\}\)`;\s*\}/,
          '',
        );
      }

      for (const m of src.matchAll(/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|lab|lch)\(/g)) {
        rawColorViolations.push(`${rel}: raw color literal "${m[0]}"`);
      }

      for (const m of src.matchAll(/\b(?:fill|stroke)="([^"]+)"/g)) {
        if (!allowedLiteralAttr.test(m[1])) {
          literalAttrViolations.push(`${rel}: off-token SVG attribute ${m[0]}`);
        }
      }

      // Catch off-token named CSS colors assigned to color constants (`const PAPER = 'white'`) or
      // passed as JSX expressions (`fill={'white'}`).
      for (const m of src.matchAll(
        /(?:\bconst\s+[A-Z0-9_]+\s*=\s*|\b(?:fill|stroke)\s*=\s*\{\s*)['"]([a-zA-Z]+)['"]/g,
      )) {
        if (NAMED_CSS_COLOR_RE.test(m[1])) {
          namedColorViolations.push(`${rel}: named CSS color "${m[1]}"`);
        }
      }

      for (const m of src.matchAll(/var\((--q-[a-z0-9-]+)\)/g)) {
        if (!definedTokens.has(m[1])) {
          undefinedVarViolations.push(`${rel}: undefined CSS token ${m[1]}`);
        }
      }
    }

    expect(rawColorViolations).toEqual([]);
    expect(literalAttrViolations).toEqual([]);
    expect(namedColorViolations).toEqual([]);
    expect(undefinedVarViolations).toEqual([]);
  });
});

describe('L7 dialog dirty-guard and window/document keydown modal-guard contracts', () => {
  // Dialogs that have no editable unsaved form draft (instant-apply, confirmation, search, or read-only).
  const NON_DRAFT_DIALOG_ALLOWLIST: Record<string, string> = {
    'features/panels/ReplaceBookConfirmDialog.tsx': 'Close and replace confirmations own no editable fields',
    'components/TopBar.tsx': 'Confirm-shutdown and close-book alert dialogs',
    'features/canvas/DraftRecovery.tsx': 'Read-only drafts survive dismissal. Discard requires a separate confirmation.',
    'features/canvas/TestPrintDialog.tsx': 'Instant-apply calibration/test-print generator dialog',
    'features/FullTreeDialog.tsx': 'Read-only chapter loading and error states. The editor mounts its own guarded dialog after loading.',
    'features/editReview/ProofingDialog.tsx': 'Search and rule settings live in the store. Only Apply changes the manuscript.',
    'features/panels/CommandPalette.tsx': 'Ephemeral keyboard command search dialog',
    'features/panels/ExportPreflightDialog.tsx': 'Export preflight confirmation dialog',
    'features/panels/SettingsDialog.tsx': 'Instant-apply preferences and MCP snippet dialog',
    'features/imposeOptions/ImposeOptionsDialog.tsx': 'Instant-apply imposition dialog. Its number fields commit on blur and QDialog flushes the focused one on close.',
    'features/bookOptions/BookOptionsDialog.tsx': 'Instant-apply commit-on-blur typography dialog (flushes on close)',
    'features/pagePaper/PagePaperDialog.tsx': 'Instant-apply page and paper dialog. Its number fields commit on blur and QDialog flushes the focused one on close.',
    'features/illustrations/IllustrationsDialog.tsx': 'Instant-apply commit-on-blur illustrations dialog (flushes caption on close)',
    'features/illustrations/ReplaceAllDialog.tsx': 'Staged batch replacement preview dialog (apply or discard without local form draft)',
    'features/bookPages/BookPagesDialog.tsx': 'Instant-apply commit-on-blur book pages dialog (flushes text on close) plus overwrite alert',
    'features/exportManuscript/ExportManuscriptDialog.tsx': 'Stateless export launcher dialog (no unsaved document edits to discard on close)',
    'features/panels/FontQuarantine.tsx': 'Confirmation alert dialog for removing a quarantined font',
    'features/landing/FormatGuide.tsx': 'Read-only list of the formats Import accepts',
    'features/landing/TutorialRemovalDialog.tsx': 'Tutorial removal confirmation dialog',
    'features/tutorial/TutorialConfirmDialog.tsx': 'Tutorial start/restart confirmation dialog',
    'ui/LazySlot.tsx': 'Read-only loading shell. The requested dialog owns its draft after loading.',
    'ui/options/QOptionsDialog.tsx': 'Shared options dialog shell forwarding caller dirtyGuard to QDialog',
  };

  // Window/document keydown listeners that are strictly passive observers, ephemeral dismissers, or active-drag cancellers.
  const PASSIVE_OR_MODAL_KEYDOWN_ALLOWLIST: Record<string, string> = {
    'features/panels/SpotlightLayer.tsx': 'Dismisses ephemeral spotlight beacon overlay on Escape',
    'ui/HoverTipLayer.tsx': 'Clears transient hover tooltip on any keypress',
    'ui/useDragFrame.ts': 'Cancels an active direct-manipulation drag on Escape before enclosing modal handles Escape',
    'ui/usePreviewLinks.ts': 'Passively records keyboard input so focus inside a dialog keeps its preview link',
    'ui/options/useOptionsState.ts': 'Passively records whether a key or a mouse made the last change, so a mouse change keeps its preview link only under the pointer',
  };

  it('requires every <QDialog> file to call useDirtyState/useDirtyGuard or be in the non-draft allowlist', () => {
    const prodFiles = walkFiles(SRC_DIR, isProductionTs);
    const dialogFiles = new Set<string>();
    const unguarded: string[] = [];
    const staleAllowlist: string[] = [];

    for (const file of prodFiles) {
      const src = stripTsComments(readFileSync(file, 'utf8'));
      if (!/<(?:QDialog|QOptionsDialog)\b/.test(src)) continue;
      const rel = path.relative(SRC_DIR, file).replaceAll('\\', '/');
      dialogFiles.add(rel);
      const callsDirty = /\buseDirty(?:State|Guard)\s*\(/.test(src);
      const isAllowlisted = rel in NON_DRAFT_DIALOG_ALLOWLIST;
      if (callsDirty && isAllowlisted) {
        staleAllowlist.push(`${rel}: already calls useDirtyState/useDirtyGuard; remove from allowlist`);
      } else if (!callsDirty && !isAllowlisted) {
        unguarded.push(rel);
      }
    }

    for (const rel of Object.keys(NON_DRAFT_DIALOG_ALLOWLIST)) {
      if (!dialogFiles.has(rel)) {
        staleAllowlist.push(`${rel}: no longer renders <QDialog>; remove from allowlist`);
      }
    }

    expect(unguarded, 'new QDialog must adopt useDirtyState or justify non-draft status').toEqual([]);
    expect(staleAllowlist).toEqual([]);
  });

  it('requires every window/document keydown listener to guard open modals or be explicitly allowlisted', () => {
    const prodFiles = walkFiles(SRC_DIR, isProductionTs);
    const keydownFiles = new Set<string>();
    const unguarded: string[] = [];
    const staleAllowlist: string[] = [];

    for (const file of prodFiles) {
      const src = stripTsComments(readFileSync(file, 'utf8'));
      if (!/(?:window|document)\.addEventListener\(\s*['"]keydown['"]/.test(src)) continue;
      const rel = path.relative(SRC_DIR, file).replaceAll('\\', '/');
      keydownFiles.add(rel);
      const hasModalGuard =
        /\bmodalDialogOpen\s*\(/.test(src) ||
        (/\[role=['"]dialog['"]\]/.test(src) && /\[role=['"]alertdialog['"]\]/.test(src));
      const isAllowlisted = rel in PASSIVE_OR_MODAL_KEYDOWN_ALLOWLIST;
      if (hasModalGuard && isAllowlisted) {
        staleAllowlist.push(`${rel}: already has modal guard; remove from allowlist`);
      } else if (!hasModalGuard && !isAllowlisted) {
        unguarded.push(rel);
      }
    }

    for (const rel of Object.keys(PASSIVE_OR_MODAL_KEYDOWN_ALLOWLIST)) {
      if (!keydownFiles.has(rel)) {
        staleAllowlist.push(`${rel}: no longer attaches global keydown; remove from allowlist`);
      }
    }

    expect(unguarded, 'global keydown listener must return early while modal dialog is open').toEqual([]);
    expect(staleAllowlist).toEqual([]);
  });
});
