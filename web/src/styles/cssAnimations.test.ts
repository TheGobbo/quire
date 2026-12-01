import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

const ANIMATION_KEYWORDS = new Set([
  'none',
  'initial',
  'inherit',
  'unset',
  'revert',
  'linear',
  'ease',
  'ease-in',
  'ease-out',
  'ease-in-out',
  'step-start',
  'step-end',
  'infinite',
  'normal',
  'reverse',
  'alternate',
  'alternate-reverse',
  'forwards',
  'backwards',
  'both',
  'running',
  'paused',
]);

function walkModuleCss(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkModuleCss(full));
    } else if (entry.isFile() && entry.name.endsWith('.module.css')) {
      out.push(full);
    }
  }
  return out.sort();
}

function stripComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

/** Extracts animation keyframe names referenced by `animation` / `animation-name` declarations. */
function referencedAnimations(css: string): string[] {
  const clean = stripComments(css);
  const refs: string[] = [];
  const declRe = /animation(?:-name)?\s*:\s*([^;{}]+);/g;
  let match: RegExpExecArray | null;
  while ((match = declRe.exec(clean)) !== null) {
    const value = match[1].trim();
    if (value === 'none') continue;
    const withoutFns = value.replace(/[a-z-]+\([^)]*\)/gi, ' ');
    for (const part of withoutFns.split(',')) {
      for (const token of part.trim().split(/\s+/)) {
        if (!token) continue;
        if (/^-?[\d.]+(?:ms|s)?$/i.test(token)) continue;
        if (ANIMATION_KEYWORDS.has(token.toLowerCase())) continue;
        refs.push(token);
      }
    }
  }
  return refs;
}

function declaredKeyframes(css: string): Set<string> {
  const clean = stripComments(css);
  const names = new Set<string>();
  const re = /@keyframes\s+([a-zA-Z0-9_-]+)/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(clean)) !== null) {
    names.add(match[1]);
  }
  return names;
}

describe('CSS Modules animation invariants', () => {
  it('defines every referenced @keyframes locally inside the same .module.css file', () => {
    const files = walkModuleCss(SRC_DIR);
    expect(files.length).toBeGreaterThan(0);

    const missing: string[] = [];
    for (const file of files) {
      const css = readFileSync(file, 'utf8');
      const declared = declaredKeyframes(css);
      for (const name of referencedAnimations(css)) {
        if (!declared.has(name)) {
          missing.push(`${path.relative(SRC_DIR, file)} references missing @keyframes ${name}`);
        }
      }
    }
    expect(missing).toEqual([]);
  });
});
