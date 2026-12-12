import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import * as Icons from './icons';

describe('Soft 1.5px icon set grammar', () => {
  const entries = Object.entries(Icons).filter(([, value]) => typeof value === 'function');

  it('exports all proven redraws and keeps Layers for Sheets view', () => {
    const names = new Set(entries.map(([name]) => name));
    for (const required of ['FindReplace', 'Checklist', 'More', 'Layers', 'Assets', 'BookPages', 'SinglePage', 'SmartTypography']) {
      expect(names.has(required), `missing icon export ${required}`).toBe(true);
    }
  });

  it('applies uniform Soft 1.5px stroke grammar to every exported icon', () => {
    expect(entries.length).toBeGreaterThanOrEqual(80);
    for (const [name, Icon] of entries) {
      const svg = renderToStaticMarkup(createElement(Icon));
      expect(svg, `${name}: missing q-icon class`).toContain('class="q-icon"');
      expect(svg, `${name}: wrong viewBox`).toContain('viewBox="0 0 24 24"');
      expect(svg, `${name}: must be stroke-only`).toContain('fill="none"');
      expect(svg, `${name}: round linecap`).toContain('stroke-linecap="round"');
      expect(svg, `${name}: round linejoin`).toContain('stroke-linejoin="round"');
      // Soft grammar forbids per-glyph fills, dashes, or hardcoded stroke widths at rest.
      expect(svg, `${name}: unexpected fill="currentColor"`).not.toContain('fill="currentColor"');
      expect(svg, `${name}: unexpected stroke-dasharray`).not.toContain('stroke-dasharray');
      expect(svg, `${name}: unexpected inline stroke-width`).not.toContain('stroke-width');
    }
  });

  it('forwards explicit color prop via inline style so .q-icon stroke: currentColor honors it', () => {
    const svg = renderToStaticMarkup(createElement(Icons.Check, { size: 12, color: 'var(--q-ink-on-accent)' }));
    expect(svg).toContain('style="color:var(--q-ink-on-accent)"');
    const inherited = renderToStaticMarkup(createElement(Icons.Check, { size: 12 }));
    expect(inherited).not.toContain('style=');
  });
});
