import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import { QOptionsDialog } from './QOptionsDialog';
import type { OptionsSectionDef } from './optionsTypes';

// A landscape phone (900x500 and under): the stage starts folded. Every other query is false.
vi.mock('../useMediaQuery', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../useMediaQuery')>();
  return {
    ...actual,
    useMediaQuery: (query: string) => query.includes('max-height: 500px'),
    usePhoneLayout: () => false,
  };
});

interface Values {
  pages: number;
}

const SECTIONS: readonly OptionsSectionDef<Values>[] = [
  { id: 'main', label: 'Main', items: [{ id: 'pages', label: 'Pages', control: 'number' }] },
];

describe('QOptionsDialog on a landscape phone', () => {
  it('renders the fold toggle for a one-view stage with no tools, so the folded stage can open', () => {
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
