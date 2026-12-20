import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('./ChangeMarks.module.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const textEditCss = readFileSync(new URL('../canvas/TextEditView.module.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const spreadCss = readFileSync(new URL('../canvas/SpreadView.module.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');

/** Every rule as its selector list and its declarations. */
function rules(source = css): { selectors: string[]; body: string }[] {
  return [...source.matchAll(/([^{}@]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
    selectors: selector.split(',').map((part) => part.trim()).filter(Boolean),
    body,
  }));
}

/** Extracts the numeric z-index declaration from a rule body, or null if absent. */
function zIndexOf(body: string): number | null {
  const match = /\bz-index:\s*(-?\d+)\s*;/.exec(body);
  return match ? Number(match[1]) : null;
}

/** True when a CSS time token is strictly zero (e.g. `0s`, `0ms`, `0.0s`). */
function isZeroTime(token: string): boolean {
  const match = /^([+-]?(?:\d+\.?\d*|\.\d+))(ms|s)$/.exec(token.trim());
  return match !== null && Number(match[1]) === 0;
}

/**
 * Checks that every `animation` shorthand and `animation-delay` declaration in `body` has zero
 * delay: rejects any second time token (seconds, milliseconds, integer, or `var()`), and rejects
 * any non-zero `animation-delay:` longhand.
 */
function expectZeroAnimationDelay(body: string) {
  for (const [, value] of body.matchAll(/\banimation-delay:\s*([^;]+);/g)) {
    for (const part of value.split(',')) {
      expect(isZeroTime(part), `unexpected non-zero animation-delay: ${part.trim()}`).toBe(true);
    }
  }
  for (const [, value] of body.matchAll(/\banimation:\s*([^;]+);/g)) {
    for (const layer of value.split(',')) {
      // Split whitespace outside var(...) parentheses so a var() token stays intact.
      const tokens = layer.trim().match(/var\([^)]*\)|\S+/g) ?? [];
      const timeTokens = tokens.filter((t) => /^[+-]?(?:\d+\.?\d*|\.\d+)(?:ms|s)$/.test(t) || t.startsWith('var(--q-dur-'));
      // First time token is animation-duration; any second time token is animation-delay.
      if (timeTokens.length >= 2) {
        expect(isZeroTime(timeTokens[1]), `unexpected non-zero animation shorthand delay: ${timeTokens[1]}`).toBe(true);
      }
    }
  }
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

  it('starts note and mark arrival animations with zero delay so neither lags behind the spotlight dim', () => {
    const animated = rules().filter((rule) =>
      rule.selectors.includes('.note') || /animation:\s*change-arrive/.test(rule.body),
    );
    expect(animated.length).toBeGreaterThanOrEqual(2);
    for (const { body } of animated) expectZeroAnimationDelay(body);
  });

  it('keeps note tools pinned beside the text without wrapping them below long notes', () => {
    const noteBody = rules().filter((rule) => rule.selectors.includes('.note')).map((r) => r.body).join('\n');
    expect(noteBody).toContain('flex-wrap: nowrap');
    const toolsBody = rules().filter((rule) => rule.selectors.includes('.noteTools')).map((r) => r.body).join('\n');
    expect(toolsBody).toContain('flex: none');
  });

  it('stacks the Text view change layer above the highest block toolbar z-index', () => {
    const toolZ = rules(textEditCss)
      .filter((rule) => rule.selectors.some((selector) => selector.includes('.msTools')))
      .map((rule) => zIndexOf(rule.body))
      .filter((z): z is number => z !== null);
    expect(toolZ.length).toBeGreaterThan(0);
    const layerZ = zIndexOf(rules().find((rule) => rule.selectors.includes('.textLayer'))?.body ?? '');
    expect(layerZ).not.toBeNull();
    expect(layerZ!).toBeGreaterThan(Math.max(...toolZ));
  });

  it('stacks change notes above the spread spine without lifting paperSlot or trapping notes inside a mark stacking context', () => {
    const spineZ = zIndexOf(rules(spreadCss).find((rule) => rule.selectors.includes('.spine'))?.body ?? '');
    expect(spineZ).not.toBeNull();
    const slotWithNote = rules(spreadCss)
      .filter((rule) => rule.selectors.some((selector) => selector.includes('.paperSlot') && selector.includes('data-change-note')))
      .map((rule) => zIndexOf(rule.body))
      .filter((z): z is number => z !== null);
    expect(slotWithNote).toEqual([]);
    const markZ = zIndexOf(rules().find((rule) => rule.selectors.includes('.mark'))?.body ?? '');
    expect(markZ).toBeNull();
    const noteZ = zIndexOf(rules().find((rule) => rule.selectors.includes('.note'))?.body ?? '');
    expect(noteZ).not.toBeNull();
    expect(noteZ!).toBeGreaterThan(spineZ!);
  });

  it('draws the arrival pulse with outline-offset instead of negative inset so edge marks never expand scroll overflow', () => {
    const arriveBlock = /@keyframes\s+change-arrive\s*\{([\s\S]*?)\}\s*\}/.exec(css)?.[0] ?? '';
    expect(arriveBlock).toContain('outline-offset');
    expect(arriveBlock).not.toMatch(/inset:\s*-/);
  });
});
