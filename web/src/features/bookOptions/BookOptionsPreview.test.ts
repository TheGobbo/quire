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
    'bookOpt.endPageLabel': 'End Page',
    'bookOpt.previewLabel': 'Book Options Preview',
    'bookOpt.previewSchematicTip': 'Schematic diagram.',
    'bookOpt.previewEstimatedTip': 'Estimated.',
    'bookOpt.previewNoteOpenerFull': 'Opener fills page',
    'bookOpt.previewNoteInlineFull': 'Inline heading may move',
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

  it('prints the Contents heading of the book language only while the title is the default', () => {
    const heading = (title: string) => {
      const v = baseValues();
      const toc = { ...v.toc, enabled: true, title };
      return resolveBookPreviewTexts({ ...v, toc }, [], null, { before: '', after: '' }, 'Sumário', fakeT)
        .tocHeading;
    };
    for (const standard of ['Contents', '', '  ']) expect(heading(standard)).toBe('Sumário');
    expect(heading('Stories')).toBe('Stories');
  });

  it('computes real-value consequence notes in true millimetres regardless of schematic drawing', () => {
    const v = baseValues();
    const normalTexts = resolveBookPreviewTexts(v, [], null, { before: 'Chapter ', after: '' }, 'Contents', fakeT);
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

  it('checks both fresh and inline opener heights independently of the schematic page size', () => {
    const v = {
      ...baseValues(), trim_height_mm: 140, margin_top_mm: 20, margin_bottom_mm: 20,
      chapter_top_space_mm: 8, chapter_break_space_mm: 6,
    };
    const texts = resolveBookPreviewTexts(v, [], null, { before: 'Chapter ', after: '' }, 'Contents', fakeT);
    for (const chapter_start of ['same_page', 'next_page', 'recto'] as const) {
      for (const singlePage of [false, true]) {
        const notes = (top: number, gap: number) => computeBookPreviewNotes(
          'chapter', { ...v, chapter_start, chapter_top_space_mm: top, chapter_break_space_mm: gap },
          bounds, gap, texts, singlePage,
        );
        expect(notes(8, 6)).toEqual([]);
        expect(notes(90, 6)).toEqual(['openerFull']);
        expect(notes(8, 90)).toEqual(chapter_start === 'same_page' ? ['inlineFull'] : []);
      }
    }
  });

  it('resolves off-view tab outlines when hovering parts belonging to another view', () => {
    const v = baseValues();
    expect(resolveBookOffView('accentRunningHead', 'chapter', v)).toBe('body');
    expect(resolveBookOffView('accentRunningHead', 'body', v)).toBeNull();
    expect(resolveBookOffView('sceneBreak', 'chapter', v)).toBe('body');
    expect(resolveBookOffView('chapterTitle', 'body', v)).toBe('chapter');
    expect(resolveBookOffView('toc', 'chapter', v)).toBe('pages');
  });

  it('draws linked-part dimensions, uploaded artwork imgs, and sets data-linked only for the active part', () => {
    const v = {
      ...baseValues(),
      chapter_top_space_mm: 24,
      chapter_heading_ornament_asset: 'flourish',
    };
    const renderView = (
      view: BookPreviewTab,
      activePart: BookPreviewLink | null,
      headingArtUrl?: string,
      values: BookOptionsFormValues = v,
      phone = false,
      effectiveChapterBreakSpaceMm = values.chapter_break_space_mm,
    ) =>
      renderBookOptionsPreview({
        ctx: {
          view,
          sectionId: 'openings',
          values,
          box: phone ? { w: 320, h: 300 } : { w: 520, h: 380 },
          phone,
          activePart,
          isLinked: (part) =>
            activePart !== null &&
            (Array.isArray(part) ? part.includes(activePart) : part === activePart),
          onPartClick: () => {},
          partClick: () => () => {},
          linkPartProps: (part) => ({
            'data-part': part,
            'data-link': part,
            'data-linked': activePart === part ? '' : undefined,
            onClick: () => {},
          }),
        },
        bounds,
        effectiveChapterBreakSpaceMm,
        defaultChapterLabel: { before: 'Chapter ', after: '' },
        defaultTocTitle: 'Contents',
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

    for (const phone of [false, true]) {
      for (const [chapter_break_space_mm, printed] of [[0, 2], [1, 2], [7.5, 7.5]]) {
        const same = { ...v, chapter_start: 'same_page' as const, chapter_break_space_mm };
        for (const part of ['chapterSink', 'inlineGap'] as const) {
          const html = renderHtml(renderView('chapter', part, undefined, same, phone, printed).figure);
          expect(html).toMatch(/data-dim="chapterSink"[^>]*><b>24 mm<\/b>/);
          expect(html).toContain(`data-dim="inlineGap" aria-hidden="true"><b>${printed} mm</b>`);
          expect(html).toMatch(new RegExp(`data-link="${part}"[^>]*data-linked=""`));
          expect(html.match(/data-linked=""/g)).toHaveLength(1);
        }
      }
    }

    const bodyRes = renderView('body', 'runningHeaders');
    const bodyHtml = renderHtml(bodyRes.figure);
    expect(bodyHtml).toContain('data-testid="book-preview-running-header-left"');
    expect(bodyHtml).toContain('data-testid="book-preview-running-header-right"');

    const pagesRes = renderView('pages', 'toc');
    const pagesHtml = renderHtml(pagesRes.figure);
    expect(pagesHtml).toMatch(/data-link="toc"[^>]*data-linked=""/);
  });

  it.each([
    { w: 520, h: 380, phone: false },
    { w: 320, h: 220, phone: true },
    { w: 334, h: 138, phone: true },
    { w: 368, h: 138, phone: true },
    { w: 800, h: 132, phone: true },
    { w: 349, h: 116, phone: true },
    { w: 334, h: 116, phone: true },
  ])('keeps text under the chapter heading for the lead-in to point at in $w x $h', (box) => {
    const art = (position: BookOptionsFormValues['chapter_heading_ornament_position']) =>
      ({ chapter_heading_ornament_asset: 'art', chapter_heading_ornament_position: position });
    const label = { chapter_label_mode: 'roman' } as const;
    const ornamental = { chapter_heading_style: 'ornamental' } as const;
    const headings: Partial<BookOptionsFormValues>[] = [
      {}, label, ornamental, { ...label, ...ornamental }, art('above'), art('below'), art('behind'),
      { ...label, ...art('above') }, { ...label, ...art('below') }, { ...label, ...art('behind') },
      { ...label, ...ornamental, ...art('above') }, { ...label, ...ornamental, ...art('behind') },
    ];
    const missing: string[] = [];
    for (const heading of headings) {
      for (const chapter_title_size_pt of [bounds.chapter_title_size_pt.default, bounds.chapter_title_size_pt.max]) {
        const html = renderHtml(
          renderBookOptionsPreview({
            ctx: {
              view: 'chapter',
              sectionId: 'openings',
              values: {
                ...baseValues(),
                running_headers: true,
                margin_top_mm: bounds.margin_top_mm.default,
                margin_bottom_mm: bounds.margin_bottom_mm.default,
                opening_lead_in: 'first_line',
                ...heading,
                chapter_title_size_pt,
              },
              box: { w: box.w, h: box.h },
              phone: box.phone,
              activePart: 'leadIn',
              isLinked: (part) => (Array.isArray(part) ? part.includes('leadIn') : part === 'leadIn'),
              onPartClick: () => {},
              partClick: () => () => {},
              linkPartProps: (part) => ({ 'data-part': part, 'data-link': part, onClick: () => {} }),
            },
            bounds,
            effectiveChapterBreakSpaceMm: 12,
            defaultChapterLabel: { before: 'Chapter ', after: '' },
            defaultTocTitle: 'Contents',
            titlePageLines: null,
            tocPreview: [],
            headingArtUrl: null,
            headingAspect: null,
            sceneArtUrl: null,
            sceneAspect: null,
            t: fakeT,
            locale: 'en',
          }).figure,
        );
        if (!/<div[^>]*data-part="leadIn"[^>]*data-linked=""[^>]*>/.test(html)) {
          missing.push(JSON.stringify({ ...heading, chapter_title_size_pt }));
        }
      }
    }
    expect(missing).toEqual([]);
  });

  // Desktop, and the stages left on 390x844, 375x667 and 360x740 phones.
  it.each([
    { w: 520, h: 380, phone: false },
    { w: 320, h: 220, phone: true },
    { w: 334, h: 138, phone: true },
    { w: 334, h: 116, phone: true },
  ])('draws each page margin in place on both pages and states its true size once in $w x $h, for Page & Paper only', (figure) => {
    const MARGINS = [
      ['marginInner', 'margin_inner_mm'],
      ['marginOuter', 'margin_outer_mm'],
      ['marginTop', 'margin_top_mm'],
      ['marginBottom', 'margin_bottom_mm'],
    ] as const;
    type Band = { l: number; t: number; w: number; h: number; dim: string | null; linked: boolean };
    const bandsOf = (
      values: BookOptionsFormValues,
      activePart: BookPreviewLink | null = null,
      pagePaperParts = true,
    ): Record<(typeof MARGINS)[number][0], Band[]> => {
      const html = renderHtml(
        renderBookOptionsPreview({
          ctx: {
            view: 'body',
            sectionId: 'page-paper',
            values,
            box: { w: figure.w, h: figure.h },
            phone: figure.phone,
            activePart,
            isLinked: (part) =>
              activePart !== null &&
              (Array.isArray(part) ? part.includes(activePart) : part === activePart),
            onPartClick: () => {},
            partClick: () => () => {},
            linkPartProps: (part) => ({ 'data-part': part, 'data-link': part, onClick: () => {} }),
          },
          bounds,
          effectiveChapterBreakSpaceMm: 12,
          defaultChapterLabel: { before: 'Chapter ', after: '' },
          defaultTocTitle: 'Contents',
          titlePageLines: null,
          tocPreview: [],
          headingArtUrl: null,
          headingAspect: null,
          sceneArtUrl: null,
          sceneAspect: null,
          pagePaperParts,
          t: fakeT,
          locale: 'en',
        }).figure,
      );
      return Object.fromEntries(
        MARGINS.map(([part]) => [
          part,
          [...html.matchAll(new RegExp(`<div[^>]*data-part="${part}"[^>]*>(.*?)</div>`, 'g'))].map((m) => {
            const unit = (name: string) =>
              Number(new RegExp(`--x-${name}:\\s*(-?[\\d.]+)`).exec(m[0])?.[1]);
            return {
              l: unit('l'), t: unit('t'), w: unit('w'), h: unit('h'),
              dim: /<b>(.*?)<\/b>/.exec(m[1])?.[1] ?? null,
              linked: m[0].includes('data-linked=""'),
            };
          }),
        ]),
      ) as Record<(typeof MARGINS)[number][0], Band[]>;
    };

    for (const page_direction of ['ltr', 'rtl'] as const) {
      for (const running_headers of [true, false]) {
        const values: BookOptionsFormValues = {
          ...baseValues(),
          page_direction,
          running_headers,
          margin_inner_mm: 21,
          margin_outer_mm: 11.5,
          margin_top_mm: 13.125,
          margin_bottom_mm: 17.25,
        };
        const where = `${page_direction} box=${figure.w}x${figure.h} heads=${running_headers}`;
        const bands = bandsOf(values);
        // Book Options has no margin fields, so its spread draws no margin parts.
        expect(Object.values(bandsOf(values, null, false)).flat(), where).toEqual([]);
        const [versoTop, rectoTop] = bands.marginTop;
        const spine = versoTop.w;
        const recto = page_direction === 'rtl' ? 0 : spine;
        expect(rectoTop.l, where).toBe(recto);
        expect(versoTop.l, where).toBe(spine - recto);

        // The inner bands meet at the spine and the outer bands end at the far page edges.
        const inner = [...bands.marginInner].sort((a, b) => a.l - b.l);
        expect(inner[0].l + inner[0].w, where).toBeCloseTo(spine, 1);
        expect(inner[1].l, where).toBeCloseTo(spine, 1);
        const outer = [...bands.marginOuter].sort((a, b) => a.l - b.l);
        expect(outer[0].l, where).toBeCloseTo(0, 1);
        expect(outer[1].l + outer[1].w, where).toBeCloseTo(2 * spine, 1);
        for (const band of [...inner, ...outer]) {
          expect(band.t, where).toBeCloseTo(rectoTop.h, 1);
          expect(band.t + band.h, where).toBeCloseTo(bands.marginBottom[0].t, 1);
        }

        for (const [part, key] of MARGINS) {
          expect(bands[part].map((band) => band.dim), `${where} ${part}`)
            .toEqual([null, `${values[key]} mm`]);
          const linked = bandsOf(values, part);
          for (const [other] of MARGINS) {
            expect(linked[other].map((band) => band.linked), `${where} ${part}/${other}`)
              .toEqual([other === part, other === part]);
          }
          // A larger margin is always drawn larger, also where the figure is at its limits.
          const axis = part === 'marginTop' || part === 'marginBottom' ? 'h' : 'w';
          const sizes = [0, 5, 12, 20, 40, 60].map(
            (mm) => bandsOf({ ...values, [key]: mm })[part][1][axis],
          );
          for (let i = 1; i < sizes.length; i += 1) {
            expect(sizes[i], `${where} ${part} step ${i}`).toBeGreaterThan(sizes[i - 1]);
          }
        }
      }
    }
  });

  it('draws the text blocks for the text direction and the spine for the binding, for Page & Paper only', () => {
    const partsOf = (values: BookOptionsFormValues, pagePaperParts: boolean, activePart: BookPreviewLink | null) => {
      const html = renderHtml(
        renderBookOptionsPreview({
          ctx: {
            view: 'body',
            sectionId: 'paper',
            values,
            box: { w: 520, h: 380 },
            phone: false,
            activePart,
            isLinked: (part) =>
              activePart !== null && (Array.isArray(part) ? part.includes(activePart) : part === activePart),
            onPartClick: () => {},
            partClick: () => () => {},
            linkPartProps: (part) => ({ 'data-part': part, 'data-link': part, onClick: () => {} }),
          },
          bounds,
          effectiveChapterBreakSpaceMm: 12,
          defaultChapterLabel: { before: 'Chapter ', after: '' },
          defaultTocTitle: 'Contents',
          titlePageLines: null,
          tocPreview: [],
          headingArtUrl: null,
          headingAspect: null,
          sceneArtUrl: null,
          sceneAspect: null,
          pagePaperParts,
          t: fakeT,
          locale: 'en',
        }).figure,
      );
      const boxes = (part: string) =>
        [...html.matchAll(new RegExp(`<div[^>]*data-part="${part}"[^>]*>`, 'g'))].map((m) => {
          const unit = (name: string) => Number(new RegExp(`--x-${name}:\\s*(-?[\\d.]+)`).exec(m[0])?.[1]);
          return { l: unit('l'), w: unit('w'), linked: m[0].includes('data-linked=""') };
        });
      return { textFlow: boxes('textFlow'), binding: boxes('binding'), inner: boxes('marginInner') };
    };
    for (const page_direction of ['ltr', 'rtl'] as const) {
      const values = { ...baseValues(), page_direction };
      expect(partsOf(values, false, null).textFlow, page_direction).toEqual([]);
      expect(partsOf(values, false, null).binding, page_direction).toEqual([]);
      const drawn = partsOf(values, true, 'textFlow');
      // One text block on each page, both lit together; the spine sits where the inner margins meet.
      expect(drawn.textFlow.map((b) => b.linked), page_direction).toEqual([true, true]);
      expect(drawn.binding.map((b) => b.linked), page_direction).toEqual([false]);
      const inner = [...drawn.inner].sort((a, b) => a.l - b.l);
      const [spine] = drawn.binding;
      expect(spine.l + spine.w / 2, page_direction).toBeCloseTo(inner[0].l + inner[0].w, 1);
      expect(partsOf(values, true, 'binding').binding.map((b) => b.linked), page_direction).toEqual([true]);
    }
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
        partClick: () => () => {},
        linkPartProps: (part) => ({
          'data-part': part,
          'data-link': part,
          onClick: () => {},
        }),
      },
      bounds,
      effectiveChapterBreakSpaceMm: 12,
      defaultChapterLabel: { before: 'Chapter ', after: '' },
      defaultTocTitle: 'Contents',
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
    // The chapter card links nowhere: its text direction is Page & Paper's.
    expect(links).toEqual(['endPage', 'toc', 'titlePage']);
  });

  it('hides folios and TOC page bars when page_number_position is none, and reflects start, first number, and size', () => {
    const render = (view: BookPreviewTab, over: Partial<BookOptionsFormValues>) =>
      renderHtml(
        renderBookOptionsPreview({
          ctx: {
            view,
            sectionId: 'heads',
            values: { ...baseValues(), ...over },
            box: { w: 520, h: 380 },
            phone: false,
            activePart: null,
            isLinked: () => false,
            onPartClick: () => {},
            partClick: () => () => {},
            linkPartProps: (part) => ({ 'data-part': part, 'data-link': part, onClick: () => {} }),
          },
          bounds,
          effectiveChapterBreakSpaceMm: 12,
          defaultChapterLabel: { before: 'Chapter ', after: '' },
          defaultTocTitle: 'Contents',
          titlePageLines: null,
          tocPreview: [],
          headingArtUrl: null,
          headingAspect: null,
          sceneArtUrl: null,
          sceneAspect: null,
          t: fakeT,
          locale: 'en',
        }).figure,
      );

    // None removes folios and folio hotspots from Chapter & Body views, while keeping running headers.
    const bodyNone = render('body', { page_number_position: 'none', running_headers: true });
    expect(bodyNone).not.toContain('data-testid="book-preview-folio-');
    expect(bodyNone).not.toContain('data-part="pageNumbers"');
    expect(bodyNone).toContain('data-testid="book-preview-running-header-left"');

    // First page vs First chapter shifts sample opener folio from 5 -> 1; First number = 241 shifts to 241.
    const chFirstPage = render('chapter', { page_number_start: { mode: 'first_page' }, page_number_first: 1 });
    expect(chFirstPage).toContain('data-testid="book-preview-folio-opener"');
    expect(chFirstPage).toMatch(/data-testid="book-preview-folio-opener"[^>]*><span>5<\/span>/);

    const chFirstChapter = render('chapter', { page_number_start: { mode: 'first_chapter' }, page_number_first: 1 });
    expect(chFirstChapter).toMatch(/data-testid="book-preview-folio-opener"[^>]*><span>1<\/span>/);

    const chVol2 = render('chapter', {
      page_number_start: { mode: 'first_chapter' },
      page_number_first: 241,
      page_number_size_pt: 11.5,
    });
    expect(chVol2).toMatch(/data-testid="book-preview-folio-opener"[^>]*data-size-pt="11\.5"[^>]*><span>241<\/span>/);

    // Body spread folios reflect page_number_size_pt independently from running_head_size_pt,
    // and every adjacent 0.5 pt step from min to max strictly increases rendered --x-fs and --x-lh.
    const bodySmall = render('body', { page_number_position: 'top_outer', page_number_size_pt: 6.5, running_head_size_pt: 12 });
    const bodyLarge = render('body', { page_number_position: 'top_outer', page_number_size_pt: 12, running_head_size_pt: 6.5 });
    expect(bodySmall).toContain('data-size-pt="6.5"');
    expect(bodyLarge).toContain('data-size-pt="12"');

    let prevFs = 0;
    let prevLh = 0;
    for (
      let pt = TEST_CONTRACT_BOUNDS.layout.page_number_size_pt.min;
      pt <= TEST_CONTRACT_BOUNDS.layout.page_number_size_pt.max + 1e-6;
      pt = Number((pt + 0.5).toFixed(1))
    ) {
      const html = render('body', { page_number_position: 'bottom_center', page_number_size_pt: pt });
      const match = html.match(/--x-fs:([0-9.]+);--x-lh:([0-9.]+)[^>]*data-testid="book-preview-folio-verso"/);
      expect(match, `expected folio font-size variables at ${pt} pt`).not.toBeNull();
      const fs = Number(match![1]);
      const lh = Number(match![2]);
      expect(fs, `font size at ${pt} pt must exceed previous step`).toBeGreaterThan(prevFs);
      expect(lh, `line height at ${pt} pt must exceed previous step`).toBeGreaterThan(prevLh);
      prevFs = fs;
      prevLh = lh;
    }
  });
});
