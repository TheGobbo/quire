import { createElement, Fragment, type ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import {
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  buildBookScaleSpecs,
  computeBookPreviewNotes,
  renderBookOptionsPreview,
  resolveBookOffView,
  resolveBookPreviewTexts,
} from '@/features/bookOptions';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';

const bounds = TEST_CONTRACT_BOUNDS.layout;

function baseValues(): BookOptionsFormValues {
  const s = makeTestVolumeSettings();
  return { ...s.layout, toc: s.toc };
}

function renderHtml(node: ReactNode): string {
  return renderToStaticMarkup(createElement(Fragment, null, node));
}

function fakeT(key: string): string {
  const map: Record<string, string> = {
    'unit.mm': 'mm',
    'bookOpt.previewBookTitle': 'The Canterville Ghost',
    'bookOpt.previewChapterHeading': 'The Ghost',
    'bookOpt.previewSampleText': 'There is a quiet room at the top of the stairs.',
    'bookOpt.previewBlankVerso': 'Blank',
    'bookOpt.previewChapter': 'Chapter',
    'bookOpt.previewTocHeading': 'Contents',
    'bookOpt.endPageLabel': 'End Page',
    'bookOpt.previewLabel': 'Book Options Preview',
    'bookOpt.previewSchematicTip': 'Schematic diagram.',
    'bookOpt.previewEstimatedTip': 'Estimated.',
    'bookOpt.previewNoteOpenerFull': 'Opener fills page',
    'bookOpt.previewNoteTitleWide': 'Title wraps or clips',
    'bookOpt.previewNoteHeadWide': 'Head overflows',
    'bookOpt.previewNoteTip': 'Based on real trim size.',
    'impose.preview.notToScale': 'Not to scale',
    'typeset.titlePage': 'Title Page',
    'typeset.toc': 'Contents',
    'pageDesign.off': 'Off',
  };
  return map[key] ?? key;
}

describe('BookOptionsPreview schematic diagram', () => {
  it('binds every schematic scale ceiling max directly from ContractBounds', () => {
    const specs = buildBookScaleSpecs(bounds);
    expect(specs.sink.max).toBe(bounds.chapter_top_space_mm.max);
    expect(specs.inlineGap.max).toBe(bounds.chapter_break_space_mm.max);
    expect(specs.after.max).toBe(bounds.chapter_after_space_mm.max);
    expect(specs.gap.max).toBe(bounds.chapter_ornament_gap_mm.max);
    expect(specs.art.max).toBe(bounds.chapter_heading_ornament_height_mm.max);
    expect(specs.scene.max).toBe(bounds.scene_break_height_mm.max);
    expect(specs.dropGap.max).toBe(bounds.drop_cap_gap_mm.max);
  });

  it('computes real-value consequence notes in true millimetres regardless of schematic drawing', () => {
    const v = baseValues();
    const normalTexts = resolveBookPreviewTexts(v, [], null, { before: 'Chapter ', after: '' }, fakeT);
    expect(computeBookPreviewNotes('chapter', v, bounds, 12, normalTexts, false)).toEqual([]);
    expect(computeBookPreviewNotes('pages', v, bounds, 12, normalTexts, false)).toEqual([]);

    // Oversized sink + space below on a tiny trim overflows the real page.
    const overflowing = {
      ...v,
      trim_height_mm: 120,
      margin_top_mm: 20,
      margin_bottom_mm: 20,
      chapter_top_space_mm: 70,
      chapter_after_space_mm: 20,
    };
    expect(computeBookPreviewNotes('chapter', overflowing, bounds, 12, normalTexts, false)).toContain(
      'openerFull',
    );

    // Unbreakable long word at huge title size triggers titleWide.
    const wideTitleTexts = { ...normalTexts, chapterTitle: 'Supercalifragilisticexpialidocious' };
    const hugeTitle = { ...v, trim_width_mm: 100, chapter_title_size_pt: 32 };
    expect(computeBookPreviewNotes('chapter', hugeTitle, bounds, 12, wideTitleTexts, false)).toContain(
      'titleWide',
    );

    // Long running head on narrow trim triggers headWide on Body Spread.
    const longHeadTexts = {
      ...normalTexts,
      versoHead: 'An Exceptionally Long Running Head Title For Narrow Pocket Editions',
    };
    const narrowTrim = { ...v, trim_width_mm: 100, running_head_size_pt: 12 };
    expect(computeBookPreviewNotes('body', narrowTrim, bounds, 12, longHeadTexts, false)).toContain(
      'headWide',
    );
  });

  it('resolves off-view tab outlines when hovering parts belonging to another view', () => {
    const v = baseValues();
    expect(resolveBookOffView('accentRunningHead', 'chapter', v)).toBe('body');
    expect(resolveBookOffView('accentRunningHead', 'body', v)).toBeNull();
    expect(resolveBookOffView('sceneBreak', 'chapter', v)).toBe('body');
    expect(resolveBookOffView('chapterTitle', 'body', v)).toBe('chapter');
    expect(resolveBookOffView('toc', 'chapter', v)).toBe('pages');
    expect(resolveBookOffView('binding', 'chapter', v)).toBeNull();
  });

  it('draws linked-part dimensions, uploaded artwork imgs, and sets data-linked only for the active part', () => {
    const v = {
      ...baseValues(),
      chapter_top_space_mm: 24,
      chapter_heading_ornament_asset: 'flourish',
    };
    const renderView = (view: BookPreviewTab, activePart: BookPreviewLink | null, headingArtUrl?: string) =>
      renderBookOptionsPreview({
        ctx: {
          view,
          sectionId: 'openings',
          values: v,
          box: { w: 520, h: 380 },
          phone: false,
          activePart,
          isLinked: (part) =>
            activePart !== null &&
            (Array.isArray(part) ? part.includes(activePart) : part === activePart),
          onPartClick: () => {},
          linkPartProps: (part) => ({
            'data-part': part,
            'data-link': part,
            'data-linked': activePart === part ? '' : undefined,
            onClick: () => {},
          }),
        },
        bounds,
        effectiveChapterBreakSpaceMm: 12,
        defaultChapterLabel: { before: 'Chapter ', after: '' },
        titlePageLines: null,
        tocPreview: [],
        headingArtUrl: headingArtUrl ?? null,
        headingAspect: null,
        sceneArtUrl: null,
        sceneAspect: null,
        t: fakeT,
        locale: 'en',
      });

    const atRest = renderView('chapter', null, 'blob:flourish');
    expect(atRest.notToScale).toBe(true);
    const restHtml = renderHtml(atRest.figure);
    expect(restHtml).toContain('data-link="chapterSink"');
    expect(restHtml).not.toContain('data-linked=""');
    expect(restHtml).toContain('data-dim="chapterSink"');
    expect(restHtml).toContain('<b>24 mm</b>');
    expect(restHtml).toContain('data-testid="book-preview-heading-ornament-img"');
    expect(restHtml).toContain('src="blob:flourish"');

    const linkedSink = renderView('chapter', 'chapterSink');
    const linkedHtml = renderHtml(linkedSink.figure);
    expect(linkedHtml).toMatch(/data-link="chapterSink"[^>]*data-linked=""/);

    const bodyRes = renderView('body', 'runningHeaders');
    const bodyHtml = renderHtml(bodyRes.figure);
    expect(bodyHtml).toContain('data-testid="book-preview-running-header-left"');
    expect(bodyHtml).toContain('data-testid="book-preview-running-header-right"');

    const pagesRes = renderView('pages', 'toc');
    const pagesHtml = renderHtml(pagesRes.figure);
    expect(pagesHtml).toMatch(/data-link="toc"[^>]*data-linked=""/);
  });

  it('reverses book page sequence in Pages view when page_direction is rtl', () => {
    const v = { ...baseValues(), page_direction: 'rtl' as const };
    const res = renderBookOptionsPreview({
      ctx: {
        view: 'pages',
        sectionId: 'pages',
        values: v,
        box: { w: 520, h: 380 },
        phone: false,
        activePart: null,
        isLinked: () => false,
        onPartClick: () => {},
        linkPartProps: (part) => ({
          'data-part': part,
          'data-link': part,
          onClick: () => {},
        }),
      },
      bounds,
      effectiveChapterBreakSpaceMm: 12,
      defaultChapterLabel: { before: 'Chapter ', after: '' },
      titlePageLines: null,
      tocPreview: [],
      headingArtUrl: null,
      headingAspect: null,
      sceneArtUrl: null,
      sceneAspect: null,
      t: fakeT,
      locale: 'en',
    });
    const html = renderHtml(res.figure);
    const links = [...html.matchAll(/data-link="([^"]+)"/g)].map((m) => m[1]);
    expect(links).toEqual(['endPage', 'textFlow', 'toc', 'titlePage']);
  });
});
