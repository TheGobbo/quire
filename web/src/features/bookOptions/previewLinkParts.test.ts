import { describe, expect, it } from 'vitest';
import type { LayoutSpec } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { layoutBodyView } from './bodySpreadPreview';
import type { BookPreviewLink } from './bookOptionsModel';
import { layoutChapterView } from './chapterPreview';
import {
  inkFill,
  isPartLinked,
  type Mark,
  offViewForLink,
  type PreviewPart,
  type PreviewViewModel,
} from './previewLinkParts';
import { buildSpreadContext, type SpreadTexts } from './previewPage';
import {
  chapterLabelText,
  labelLineType,
  labelWordFor,
  PREVIEW_CAP_HEIGHT,
  romanNumeral,
  type TextMeasure,
  wrapWords,
} from './previewType';

const bounds = TEST_CONTRACT_BOUNDS.layout;
/** Monospaced stand-in so geometry is deterministic: half an em per character plus tracking. */
const measure: TextMeasure = (text, size, style) =>
  [...text].length * size * (0.5 + (style?.trackEm ?? 0));
const texts: SpreadTexts = {
  bookTitle: 'The Parcel',
  versoHead: 'A. Author',
  chapterTitle: 'Preface',
  partTitle: 'Part One',
  labelWord: { before: 'Chapter ', after: '' },
  sampleWords: 'The bell had rung twice before anyone in the house thought to answer it and by the time Maren reached the door the visitor had gone leaving only a parcel'.split(' '),
};

function layoutWith(over: Partial<LayoutSpec> = {}): LayoutSpec {
  return { ...makeTestVolumeSettings().layout, ...over };
}

function chapter(over: Partial<LayoutSpec> = {}, inlineGap = 12, aspect: number | null = 3) {
  const ctx = buildSpreadContext(layoutWith(over), bounds, measure, texts);
  return { ctx, model: layoutChapterView(ctx, inlineGap, { aspect }, 'blank verso') };
}

function body(over: Partial<LayoutSpec> = {}) {
  const ctx = buildSpreadContext(layoutWith(over), bounds, measure, texts);
  return layoutBodyView(ctx, { aspect: null });
}

function walk(marks: readonly Mark[], visit: (m: Mark) => void) {
  for (const m of marks) {
    visit(m);
    if (m.k === 'group') walk(m.children, visit);
  }
}

function group(model: PreviewViewModel, testId: string) {
  let found: Extract<Mark, { k: 'group' }> | null = null;
  walk(model.marks, (m) => {
    if (m.k === 'group' && m.testId === testId) found = m;
  });
  return found as Extract<Mark, { k: 'group' }> | null;
}

function texts_(marks: readonly Mark[]): Array<Extract<Mark, { k: 'text' }>> {
  const out: Array<Extract<Mark, { k: 'text' }>> = [];
  walk(marks, (m) => {
    if (m.k === 'text') out.push(m);
  });
  return out;
}

function parts(model: PreviewViewModel, link: BookPreviewLink): PreviewPart[] {
  return model.parts.filter((p) => p.link === link);
}

const targets = { headings: true, drop_cap: true, rules: true, running_head: false };

describe('isPartLinked', () => {
  const title: PreviewPart = { link: 'chapterTitle', kind: 'ring', box: { x: 0, y: 0, w: 1, h: 1 }, accent: 'headings' };
  const head: PreviewPart = { link: 'runningHeaders', kind: 'ring', box: { x: 0, y: 0, w: 1, h: 1 }, accent: 'running_head' };

  it('lights a part for its own control and nothing for no control', () => {
    expect(isPartLinked(title, 'chapterTitle', targets)).toBe(true);
    expect(isPartLinked(title, null, targets)).toBe(false);
    expect(isPartLinked(title, 'chapterLabel', targets)).toBe(false);
  });

  it('lights inked parts for the ink only while their target is on', () => {
    expect(isPartLinked(title, 'accentInk', targets)).toBe(true);
    expect(isPartLinked(head, 'accentInk', targets)).toBe(false);
  });

  it('lights a target chip’s parts whether or not the target is on', () => {
    expect(isPartLinked(head, 'accentRunningHead', targets)).toBe(true);
    expect(isPartLinked(head, 'accentHeadings', targets)).toBe(false);
    expect(isPartLinked(title, 'accentHeadings', { ...targets, headings: false })).toBe(true);
  });

  it('prints accent marks in the accent only while the ink and the target are on', () => {
    const paper = { ink: 'INK', muted: 'MUTED' };
    expect(inkFill({ accent: 'headings' }, '#8B2626', targets, paper)).toBe('#8B2626');
    expect(inkFill({ accent: 'running_head' }, '#8B2626', targets, paper)).toBe('INK');
    expect(inkFill({ accent: 'headings' }, null, targets, paper)).toBe('INK');
    expect(inkFill('muted', '#8B2626', targets, paper)).toBe('MUTED');
  });
});

describe('off-view outline', () => {
  it('points at the view that draws the hovered part when the current one does not', () => {
    const ch = chapter().model;
    const bd = body();
    type View = 'chapter' | 'body';
    const off = (link: BookPreviewLink | null, cur: View) => {
      const chapterView = { view: 'chapter' as View, model: ch };
      const bodyView = { view: 'body' as View, model: bd };
      return cur === 'chapter'
        ? offViewForLink(link, chapterView, bodyView, targets)
        : offViewForLink(link, bodyView, chapterView, targets);
    };
    // A recto opener has a blank facing page, so running heads show only on the body spread.
    expect(off('runningHeaders', 'chapter')).toBe('body');
    expect(off('runningHeaders', 'body')).toBeNull();
    expect(off('leadIn', 'body')).toBe('chapter');
    expect(off('dropCap', 'chapter')).toBeNull();
    expect(off(null, 'chapter')).toBeNull();
  });
});

describe('chapter view', () => {
  it('glides the opener down by the sink, and by tail plus inline gap on Same page', () => {
    let prev = -1;
    for (const sink of [0, 10, 24, 60, bounds.chapter_top_space_mm.max]) {
      const g = group(chapter({ chapter_top_space_mm: sink }).model, 'book-preview-opening-group');
      expect(g?.glideY).toBe(sink);
      expect(g!.glideY!).toBeGreaterThan(prev);
      prev = g!.glideY!;
    }
    const { ctx, model } = chapter({ chapter_start: 'same_page' }, 18);
    expect(group(model, 'book-preview-opening-group')?.glideY).toBeCloseTo(3 * ctx.leadingMm + 18);
    expect(parts(model, 'inlineGap')).toHaveLength(1);
    expect(parts(model, 'chapterSink')).toHaveLength(0);
  });

  it('prints a label line only while a label mode is on, in capitals unless small caps', () => {
    expect(group(chapter().model, 'book-preview-chapter-heading')!.children).toHaveLength(1);
    const labeled = chapter({ chapter_label_mode: 'labeled_roman' }).model;
    const heading = texts_(group(labeled, 'book-preview-chapter-heading')!.children);
    expect(heading.map((m) => m.text)).toEqual(['CHAPTER XII', 'Preface']);
    expect(parts(labeled, 'chapterLabel')).toHaveLength(1);
    const small = chapter({ chapter_label_mode: 'number', chapter_title_case: 'small_caps' }).model;
    const label = texts_(group(small, 'book-preview-chapter-heading')!.children)[0];
    expect(label.text).toBe('12');
    expect(label.type?.smallCaps).toBe(true);
  });

  it('separates every stacked part by exactly one heading gap', () => {
    const gap = 5;
    const cases: Array<[Partial<LayoutSpec>, number]> = [
      [{}, 0],
      [{ chapter_label_mode: 'number' }, 1],
      [{ chapter_heading_style: 'ornamental' }, 1],
      [{ chapter_label_mode: 'number', chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'above' }, 2],
      [{ chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'behind' }, 0],
      [{ chapter_heading_style: 'ornamental', chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'below' }, 1],
    ];
    for (const [over, bands] of cases) {
      const gaps = parts(chapter({ ...over, chapter_ornament_gap_mm: gap }).model, 'chapterGap');
      expect(gaps, JSON.stringify(over)).toHaveLength(bands);
      for (const b of gaps) expect(b.box.h).toBe(gap);
    }
  });

  it('centres art behind the heading at its opacity whatever the heading alignment', () => {
    const { ctx, model } = chapter({
      chapter_heading_style: 'left',
      chapter_heading_ornament_asset: 'vine',
      chapter_heading_ornament_position: 'behind',
      chapter_heading_ornament_opacity: 0.3,
    });
    const g = group(model, 'book-preview-heading-ornament')!;
    expect(g.data).toEqual({ position: 'behind', align: 'center' });
    const art = g.children[0] as Extract<Mark, { k: 'art' }>;
    expect(art.opacity).toBe(0.3);
    expect(art.box.x + art.box.w / 2).toBeCloseTo(ctx.recto.x + ctx.recto.w / 2);
    // Above or below, the art prints at full strength.
    const above = group(
      chapter({ chapter_heading_ornament_asset: 'vine', chapter_heading_ornament_position: 'above', chapter_heading_ornament_opacity: 0.3 }).model,
      'book-preview-heading-ornament',
    )!;
    expect((above.children[0] as Extract<Mark, { k: 'art' }>).opacity).toBe(1);
  });

  it('spans a drop cap from the first line’s cap height to the last spanned baseline', () => {
    for (const lines of [2, 3, 5]) {
      const { ctx, model } = chapter({ drop_cap: { mode: 'typographic', lines, gap_mm: 1.5 } });
      const g = model.capGuides!;
      expect(g.baseline - g.capTop).toBeCloseTo((lines - 1) * ctx.leadingMm + ctx.bodyMm * PREVIEW_CAP_HEIGHT);
      expect(g.gapW).toBe(1.5);
    }
    expect(chapter().model.capGuides).toBeNull();
  });

  it('styles exactly the lead-in words the setting picks', () => {
    const leadWords = (over: Partial<LayoutSpec>) => {
      const lines: Array<Extract<Mark, { k: 'line' }>> = [];
      walk(chapter(over).model.marks, (m) => {
        if (m.k === 'line') lines.push(m);
      });
      return lines.map((l) => l.words.filter((w) => w.lead).length);
    };
    expect(leadWords({}).every((n) => n === 0)).toBe(true);
    const words = leadWords({ opening_lead_in: 'words', opening_lead_in_words: 5 });
    expect(words.reduce((a, b) => a + b, 0)).toBe(5);
    const firstLine = leadWords({ opening_lead_in: 'first_line' });
    expect(firstLine[0]).toBeGreaterThan(0);
    expect(firstLine.slice(1).every((n) => n === 0)).toBe(true);
    const upper = chapter({ opening_lead_in: 'words', opening_lead_in_words: 2, opening_lead_in_style: 'uppercase' }).model;
    const first: string[] = [];
    walk(upper.marks, (m) => {
      if (m.k === 'line') first.push(...m.words.filter((w) => w.lead).map((w) => w.text));
    });
    expect(first).toEqual(['THE', 'BELL']);
  });

  it('notes an opener that pushes the text off the page, and only then', () => {
    expect(chapter().model.notes).toEqual([]);
    const full = chapter({
      chapter_top_space_mm: bounds.chapter_top_space_mm.max,
      chapter_after_space_mm: bounds.chapter_after_space_mm.max,
      chapter_heading_ornament_asset: 'vine',
      chapter_heading_ornament_position: 'above',
      chapter_heading_ornament_height_mm: bounds.chapter_heading_ornament_height_mm.max,
    });
    expect(full.model.notes).toContain('openerFull');
  });
});

describe('body spread', () => {
  it('draws running heads only while headers are on, and notes a head that is cut off', () => {
    expect(group(body(), 'book-preview-running-header-left')).not.toBeNull();
    expect(group(body({ running_headers: false }), 'book-preview-running-header-left')).toBeNull();
    const wide = buildSpreadContext(
      layoutWith({ running_head_size_pt: bounds.running_head_size_pt.max, running_head_tracking_em: bounds.running_head_tracking_em.max }),
      bounds,
      measure,
      { ...texts, versoHead: 'An Author With A Remarkably Long Name Indeed' },
    );
    expect(layoutBodyView(wide, { aspect: null }).notes).toContain('headWide');
    expect(body().notes).toEqual([]);
  });

  it('prints the recto head picked by Recto shows', () => {
    const recto = (running_head_recto: LayoutSpec['running_head_recto']) =>
      texts_(group(body({ running_head_recto }), 'book-preview-running-header-right')!.children)[0].text;
    expect(recto('chapter')).toBe('Preface');
    expect(recto('book')).toBe('The Parcel');
    expect(recto('part_and_chapter')).toBe('Part One · Preface');
  });
});

describe('preview type', () => {
  it('writes roman numerals and label lines for every mode', () => {
    expect([1, 4, 9, 12, 14, 40, 1994].map(romanNumeral)).toEqual(['I', 'IV', 'IX', 'XII', 'XIV', 'XL', 'MCMXCIV']);
    const kapitel = { before: 'Kapitel ', after: '' };
    const counter = { before: '第', after: '章' };
    expect(chapterLabelText('none', kapitel, 12)).toBeNull();
    expect(chapterLabelText('number', kapitel, 12)).toBe('12');
    expect(chapterLabelText('roman', kapitel, 12)).toBe('XII');
    expect(chapterLabelText('labeled_number', kapitel, 12)).toBe('Kapitel 12');
    expect(chapterLabelText('labeled_roman', kapitel, 12)).toBe('Kapitel XII');
    expect(chapterLabelText('labeled_number', counter, 12)).toBe('第12章');
  });

  it('prints typed label text before the numeral and the book word when nothing is typed', () => {
    const chapitre = { before: 'Chapitre ', after: '' };
    expect(labelWordFor(null, chapitre)).toBe(chapitre);
    expect(labelWordFor('   ', chapitre)).toBe(chapitre);
    expect(chapterLabelText('labeled_roman', labelWordFor(' Book ', chapitre), 12)).toBe('Book XII');
  });

  it('keeps the label line between 8 and 11 pt and its tracking within the title bound', () => {
    for (const size of [bounds.chapter_title_size_pt.min, 15, bounds.chapter_title_size_pt.max]) {
      const t = labelLineType(layoutWith({ chapter_title_size_pt: size, chapter_title_tracking_em: 0.35 }), bounds.chapter_title_tracking_em.max);
      expect(t.sizePt).toBeGreaterThanOrEqual(8);
      expect(t.sizePt).toBeLessThanOrEqual(11);
      expect(t.trackEm).toBeLessThanOrEqual(bounds.chapter_title_tracking_em.max);
    }
  });

  it('wraps so no line exceeds the measure unless it is a single word', () => {
    const lines = wrapWords('The Night Garden at the End of the Long Winter Supercalifragilistic', 20, 3, measure);
    for (const line of lines) {
      if (line.includes(' ')) expect(measure(line, 3)).toBeLessThanOrEqual(20);
    }
    expect(lines.join(' ')).toBe('The Night Garden at the End of the Long Winter Supercalifragilistic');
  });
});
