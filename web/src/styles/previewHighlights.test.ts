import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

/**
 * A preview part a person points at or links to from a field takes the accent, on every preview:
 * hover and link highlights read `--q-figure-accent`, the accent tuned for cream paper.
 * `--q-guide-nonprint` belongs to non-printing guides (fold, trim, margin, crop frame) only.
 */
const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SKIP_DIRS = new Set([path.join(SRC_DIR, 'wasm-pkg'), path.join(SRC_DIR, 'dev')]);
const GUIDE_TOKEN = '--q-guide-nonprint';
/** Selectors of an interaction highlight: pointer hover, or a part linked to a field. */
const HIGHLIGHT_SELECTOR_RE = /:hover|\[data-link-accent\]|\[data-linked\]|Linked\b/;
/** A constant that names the accent drawn on paper. */
const PAPER_ACCENT_RE = /\bPAPER_ACCENT\s*=\s*['"`]([^'"`]+)['"`]/g;

function walk(dir: string, predicate: (file: string) => boolean): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(full)) out.push(...walk(full, predicate));
    } else if (entry.isFile() && predicate(full)) {
      out.push(full);
    }
  }
  return out.sort();
}

/** Innermost `selector { declarations }` pairs, comments removed. */
function rules(css: string): { selector: string; body: string }[] {
  const out: { selector: string; body: string }[] = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  for (const match of css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(re)) {
    out.push({ selector: match[1].trim(), body: match[2] });
  }
  return out;
}

describe('preview highlights follow the accent', () => {
  it('never paints a hover or link highlight with the non-printing guide token', () => {
    const offending = walk(SRC_DIR, (file) => file.endsWith('.module.css')).flatMap((file) =>
      rules(readFileSync(file, 'utf8'))
        .filter(({ selector, body }) => HIGHLIGHT_SELECTOR_RE.test(selector) && body.includes(GUIDE_TOKEN))
        .map(({ selector }) => `${path.relative(SRC_DIR, file)}: ${selector}`),
    );
    expect(offending).toEqual([]);
  });

  it('draws the paper accent of every figure with --q-figure-accent', () => {
    const constants = walk(SRC_DIR, (file) => /\.tsx?$/.test(file) && !/\.test\.tsx?$/.test(file)).flatMap(
      (file) =>
        [...readFileSync(file, 'utf8').matchAll(PAPER_ACCENT_RE)].map(
          (match) => `${path.relative(SRC_DIR, file)}: ${match[1]}`,
        ),
    );
    expect(constants.length).toBeGreaterThan(0);
    expect(constants.filter((entry) => !entry.endsWith('var(--q-figure-accent)'))).toEqual([]);
  });
});
