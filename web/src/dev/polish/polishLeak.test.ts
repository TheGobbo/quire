import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const POLISH_DIR = path.dirname(fileURLToPath(import.meta.url));
const WEB_DIR = path.resolve(POLISH_DIR, '../../..');
const SKIP_DIRS = new Set(
  ['node_modules', 'dist', 'test-results', 'playwright-report', 'src/wasm-pkg', 'src/dev/polish'].map((dir) =>
    path.join(WEB_DIR, dir),
  ),
);
const TEXT_FILE_RE = /\.(?:ts|tsx|js|mjs|css|html|json|svg)$/;

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (!SKIP_DIRS.has(full)) out.push(...walk(full));
    } else if (entry.isFile() && TEXT_FILE_RE.test(entry.name)) {
      out.push(full);
    }
  }
  return out.sort();
}

function linesMatching(pattern: RegExp): string[] {
  const hits: string[] = [];
  for (const file of walk(WEB_DIR)) {
    readFileSync(file, 'utf8')
      .split('\n')
      .forEach((line, idx) => {
        if (pattern.test(line)) hits.push(`${path.relative(WEB_DIR, file)}:${idx + 1}: ${line.trim()}`);
      });
  }
  return hits;
}

describe('polish candidates stay in the dev polish folder', () => {
  it('keeps every data-polish-* variant hook out of the shipped app', () => {
    // A hook outside this folder is a visual decision the owner has not made yet. Apply the
    // pick in production code and delete the losing candidates before the change lands.
    expect(linesMatching(/data-polish-|dataset\.polish/)).toEqual([]);
  });

  it('loads the dev polish folder from its development-only mount points alone', () => {
    const files = new Set(linesMatching(/dev\/polish/).map((hit) => hit.split(':')[0]));
    expect([...files]).toEqual(['polish.html', 'src/main.tsx']);

    // `import.meta.env.DEV` is `false` in a build, so the guarded import is dropped from it.
    const main = readFileSync(path.join(WEB_DIR, 'src/main.tsx'), 'utf8').split('\n');
    const mounts = main.flatMap((line, idx) => (line.includes('dev/polish') ? [idx] : []));
    expect(mounts).toHaveLength(1);
    expect(main[mounts[0] - 1]).toBe('if (import.meta.env.DEV) {');
  });
});
