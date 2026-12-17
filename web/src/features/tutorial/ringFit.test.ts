import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const CSS = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), 'Tutorial.module.css'), 'utf8');

/** The body of the first rule or at-rule that opens with `head`, up to its closing brace at line start. */
function block(head: string): string {
  const at = CSS.indexOf(`${head} {`);
  expect(at, head).toBeGreaterThanOrEqual(0);
  return CSS.slice(at, CSS.indexOf('\n}', at));
}

describe('the tutorial ring', () => {
  it('pings the same fixed distance on every side of every target', () => {
    // A ping fitted to a target or a side would read a variable, a calc() or more than one length.
    for (const name of ['ringPing', 'ringPingAgain']) {
      expect(block(`@keyframes ${name}`), name).toMatch(/80%, to \{ inset: -38px; opacity: 0; \}/);
    }
  });

  it('keeps one fixed halo and is never clipped, so only the window edge cuts it', () => {
    const ring = block('.ring');
    expect(ring).toMatch(/--ring-halo: 0 0 3px 1px [^,]+,\s+0 0 14px 4px /);
    expect(CSS).not.toMatch(/--ring-reach|--ring-glow/);
    expect(CSS.match(/\.ring[^{]*\{[^}]*\}/g)?.join('\n')).not.toMatch(/clip-path|overflow: hidden/);
  });
});
