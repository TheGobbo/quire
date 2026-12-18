import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('./ChangeMarks.module.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

/** Every rule as its selector list and its declarations. */
function rules(): { selectors: string[]; body: string }[] {
  return [...css.matchAll(/([^{}@]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
    selectors: selector.split(',').map((part) => part.trim()).filter(Boolean),
    body,
  }));
}

describe('change mark styles', () => {
  it('pulses on arrival only around a mark whose own colour is the change, never a Before and After frame', () => {
    const pulses = rules().filter((rule) => /animation:\s*change-arrive/.test(rule.body)).flatMap((rule) => rule.selectors);
    expect(pulses.length).toBeGreaterThan(0);
    for (const selector of pulses) expect(selector).toContain(':not([data-compare])');
  });

  it('colours the Before glyphs in one colour and leaves their width alone, so the lines break as the live paragraph does', () => {
    const glyph = rules().filter((rule) => rule.selectors.some((selector) => selector.startsWith('.glyph')));
    expect(glyph.length).toBeGreaterThan(0);
    for (const { body } of glyph) {
      expect(body).not.toContain('--q-figure-accent');
      expect(body).not.toMatch(/padding/);
    }
  });
});
