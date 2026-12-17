import { describe, expect, it } from 'vitest';
import type { AddedPage, BookPageEntry, LayoutSpec } from '@/client/types';
import { defaultTranslator } from '@/i18n';
import {
  buildAddedPagePositionOptions,
  generateAddedPageId,
  halfTitleFallbackText,
  halfTitlePrintedText,
  isArtworkOnAnotherPage,
  makeNewAddedPage,
  optionValueToPosition,
  pageArtworkMinZoom,
  positionToOptionValue,
  targetToRailId,
} from './bookPagesModel';

describe('bookPagesModel', () => {
  it('round-trips AddedPagePosition keys including before_contents and after_divider node IDs', () => {
    const positions = [
      { slot: 'before_title' as const },
      { slot: 'after_title' as const },
      { slot: 'before_contents' as const },
      { slot: 'after_contents' as const },
      { slot: 'after_divider' as const, node_id: 42 },
      { slot: 'before_end' as const },
    ];
    for (const pos of positions) {
      expect(optionValueToPosition(positionToOptionValue(pos))).toEqual(pos);
    }
    expect(positionToOptionValue({ slot: 'before_contents' })).toBe('before_contents');
  });

  it('produces stable rail IDs for every PageDesignTarget kind', () => {
    expect(targetToRailId({ kind: 'title_page' })).toBe('title');
    expect(targetToRailId({ kind: 'end_page' })).toBe('end');
    expect(targetToRailId({ kind: 'divider_page', nodeId: 7, title: 'Part I' })).toBe('div:7');
    expect(targetToRailId({ kind: 'added_page', id: 'pg-1' })).toBe('add:pg-1');
  });

  it('builds a valid AddedPage draft with unique id and expected defaults', () => {
    const existing: AddedPage[] = [];
    const id = generateAddedPageId('dedication', existing);
    const draft = makeNewAddedPage({
      id,
      kind: 'dedication',
      name: 'Dedication',
      position: { slot: 'after_title' },
    });
    expect(draft.id).toBe('dedication-1');
    expect(draft.kind).toBe('dedication');
    expect(draft.enabled).toBe(true);
    expect(draft.position).toEqual({ slot: 'after_title' });
    expect(draft.starts_on).toBe('recto');
  });

  it('finds an image on another page wherever the book shows it, and never counts the page itself', () => {
    const dedication = { ...makeNewAddedPage({
      id: 'dedication-1', kind: 'dedication', name: 'Dedication', position: { slot: 'after_title' },
    }), asset_id: 'plate' };
    const title = { kind: 'title_page' } as const;
    const shared = (layout: Partial<LayoutSpec>) =>
      isArtworkOnAnotherPage({ title_page_asset: 'plate', ...layout } as LayoutSpec, title, 'plate');
    expect(shared({})).toBe(false);
    expect(shared({ end_page_asset: 'other' })).toBe(false);
    expect(shared({ end_page_asset: 'plate' })).toBe(true);
    expect(shared({ divider_page_assets: { 7: 'plate' } })).toBe(true);
    expect(shared({ added_pages: [dedication] })).toBe(true);
    // Replacing a library image that only the other page shows still changes that page.
    expect(shared({ title_page_asset: null, end_page_asset: 'plate' })).toBe(true);
  });

  it('resolves pageArtworkMinZoom strictly from ContractBounds and builds shared position options with before_contents', () => {
    const paBounds = {
      zoom: { min: 0.25, max: 3, default: 1 },
      cover_zoom_min: 1,
      offset_x: { min: -1, max: 1, default: 0 },
      offset_y: { min: -1, max: 1, default: 0 },
    };
    expect(pageArtworkMinZoom('cover', paBounds)).toBe(1);
    expect(pageArtworkMinZoom('contain', paBounds)).toBe(0.25);
    expect(pageArtworkMinZoom('margins', paBounds)).toBe(0.25);

    const bookPages: BookPageEntry[] = [
      {
        key: { kind: 'divider_page', node_id: 9 },
        title: 'Part I',
        level: 1,
        enabled: true,
        exact: true,
        has_artwork: false,
        facing: 'none',
        chapters_after: 2,
      },
    ];
    const opts = buildAddedPagePositionOptions({ bookPages, t: defaultTranslator.t });
    expect(opts.map((o) => o.value)).toEqual([
      'before_title',
      'after_title',
      'before_contents',
      'after_contents',
      'after_divider:9',
      'before_end',
    ]);
  });

  it('prints the book title for an untitled Half-Title page and falls back to page name only when book title is empty', () => {
    expect(halfTitleFallbackText('The Canterville Ghost', 'Half-title')).toBe('The Canterville Ghost');
    expect(halfTitleFallbackText('   ', 'Half-title')).toBe('Half-title');
    expect(
      halfTitlePrintedText({ heading: null, text: null, name: 'Half-title' }, 'The Canterville Ghost'),
    ).toBe('The Canterville Ghost');
    expect(
      halfTitlePrintedText({ heading: null, text: 'Custom Half Title', name: 'Half-title' }, 'The Canterville Ghost'),
    ).toBe('Custom Half Title');
    expect(
      halfTitlePrintedText({ heading: null, text: null, name: 'Half-title' }, ''),
    ).toBe('Half-title');
  });
});
