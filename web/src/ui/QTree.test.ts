import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { QTree, QTreeItem, type QTreeNode } from './QTree';

function book(chapters: number): QTreeNode[] {
  return [
    {
      value: 'part',
      label: 'Part One',
      children: Array.from({ length: 3 }, (_, i) => ({ value: `p${i}`, label: `Prologue ${i + 1}` })),
    },
    ...Array.from({ length: chapters }, (_, i) => ({ value: `c${i + 1}`, label: `Chapter ${i + 1}` })),
  ];
}

function render(items: QTreeNode[], value: string | null, expanded: string[] = []) {
  return renderToStaticMarkup(
    createElement(QTree, {
      items,
      value,
      expanded,
      onChange: () => {},
      ariaLabel: 'Chapters',
      renderItem: (node: QTreeNode) =>
        createElement(QTreeItem, {
          value: node.value,
          label: node.label,
          branch: node.children !== undefined,
          testId: `row-${node.value}`,
        }),
    }),
  );
}

const rowCount = (html: string) => html.match(/role="treeitem"/g)?.length ?? 0;

describe('QTree windowing', () => {
  it('mounts the same number of rows for a book of 30 or 6,000 chapters', () => {
    const small = rowCount(render(book(30), null));
    const large = rowCount(render(book(6000), null));
    expect(small).toBeGreaterThan(0);
    expect(large).toBe(small);
    expect(large).toBeLessThan(60);
  });

  it('keeps the selected row mounted wherever it is, so the tab stop never leaves the page', () => {
    const html = render(book(6000), 'c5000');
    expect(html).toContain('data-testid="row-c5000"');
    expect(rowCount(html)).toBe(rowCount(render(book(6000), null)) + 1);
  });

  it('describes every row by its place in the whole tree, mounted or not', () => {
    const html = render(book(6000), 'c5000');
    const row = /<div[^>]*data-testid="row-c5000"[^>]*>/.exec(html)?.[0] ?? '';
    expect(row).toContain('aria-level="1"');
    expect(row).toContain('aria-posinset="5001"');
    expect(row).toContain('aria-setsize="6001"');
  });

  it('shows children of an expanded branch one level deeper, and none of a collapsed one', () => {
    expect(render(book(10), null)).not.toContain('row-p0');
    const open = render(book(10), null, ['part']);
    const child = /<div[^>]*data-testid="row-p0"[^>]*>/.exec(open)?.[0] ?? '';
    expect(child).toContain('aria-level="2"');
    expect(child).toContain('aria-setsize="3"');
  });
});
