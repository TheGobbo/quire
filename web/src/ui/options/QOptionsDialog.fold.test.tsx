import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QOptionsDialog } from './QOptionsDialog';
import type { OptionsSectionDef } from './optionsTypes';

interface Values {
  pages: number;
}

const SECTIONS: readonly OptionsSectionDef<Values>[] = [
  { id: 'main', label: 'Main', items: [{ id: 'pages', label: 'Pages', control: 'number' }] },
];

describe('QOptionsDialog on a landscape phone', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('renders the fold toggle for a one-view stage with no tools, so the folded stage can open', () => {
    // A landscape phone (900x500 and under): the stage starts folded. Every other query is false.
    vi.stubGlobal('window', {
      matchMedia: (query: string) => ({ matches: query.includes('max-height: 500px') }),
      addEventListener: () => {},
      removeEventListener: () => {},
    });
    const html = renderToStaticMarkup(
      <QOptionsDialog<Values>
        open
        onOpenChange={() => {}}
        title="Split"
        sections={SECTIONS}
        values={{ pages: 320 }}
        onChange={() => {}}
        preview={{
          ariaLabel: 'Volumes',
          views: [{ id: 'bar', label: 'Bar' }],
          render: () => ({ figure: <div data-testid="demo-figure" /> }),
        }}
      />,
    );
    expect(html).toMatch(/data-collapsed="true"/);
    expect(html).toContain('data-testid="btn-toggle-options-preview"');
  });
});
