import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const E2E_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../e2e');

function walkTsFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkTsFiles(full));
    } else if (entry.isFile() && /\.(?:ts|tsx|mjs|js)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out.sort();
}

describe('E2E suite hygiene guardrails', () => {
  it('assigns a unique two-digit numeric prefix to every Playwright spec file', () => {
    const specFiles = readdirSync(E2E_DIR)
      .filter((name) => name.endsWith('.spec.ts'))
      .sort();
    expect(specFiles.length).toBeGreaterThan(0);

    const seenPrefixes = new Map<string, string>();
    const violations: string[] = [];
    for (const file of specFiles) {
      const match = /^(\d{2})-/.exec(file);
      if (!match) {
        violations.push(`${file}: missing leading NN- numeric prefix`);
        continue;
      }
      const prefix = match[1];
      const existing = seenPrefixes.get(prefix);
      if (existing) {
        violations.push(`${file}: duplicate prefix "${prefix}-" already used by ${existing}`);
      } else {
        seenPrefixes.set(prefix, file);
      }
    }
    expect(violations).toEqual([]);
  });

  it('forbids arbitrary page.waitForTimeout sleeps across web/e2e/', () => {
    const files = walkTsFiles(E2E_DIR);
    const violations: string[] = [];
    for (const file of files) {
      const rel = path.relative(E2E_DIR, file);
      const lines = readFileSync(file, 'utf8').split('\n');
      lines.forEach((line, idx) => {
        if (/\bwaitForTimeout\s*\(/.test(line)) {
          violations.push(`${rel}:${idx + 1}: ${line.trim()}`);
        }
      });
    }
    expect(violations).toEqual([]);
  });
});
