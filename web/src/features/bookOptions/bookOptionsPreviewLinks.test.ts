import { createElement, Fragment, isValidElement, type ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { findPartOwner, walkShownFields } from '@/ui/options/useOptionsState';
import {
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  buildBookOptionsSections,
  renderBookOptionsPreview,
} from './index';

const bounds = TEST_CONTRACT_BOUNDS.layout;
const VIEWS: readonly BookPreviewTab[] = ['chapter', 'body', 'pages'];

const noopText = {
  draft: null,
  error: null,
  setDraft: () => {},
  commit: async () => {},
  cancel: () => {},
};

function sectionsFor(ornaments: readonly string[]) {
  return buildBookOptionsSections({
    bounds,
    fontFamilies: ['Liberation Serif'],
    ornaments: [...ornaments],
    initialsByLetter: {},
    artworkDiagnostics: [],
    defaultChapterLabel: { before: 'Chapter ', after: '' },
    defaultTocTitle: 'Contents',
    language: makeTestVolumeSettings().language ?? null,
    locale: 'en',
    bookHasGroups: false,
    maxTocLevel: 2,
    customPageCount: 0,
    labelTextField: noopText,
    inkField: noopText,
    sceneBreakField: noopText,
    tocTitleField: noopText,
    t: (k) => k,
    tp: (k) => k,
    onOpenAssets: () => {},
    onOpenBookPages: () => {},
  });
}

function base(): BookOptionsFormValues {
  const s = makeTestVolumeSettings();
  return { ...s.layout, toc: s.toc };
}

/** Book states that between them draw every part the preview can draw. */
const STATES: ReadonlyArray<[string, Partial<BookOptionsFormValues>]> = [
  ['defaults', {}],
  ['label, art above, ornamental rule', {
    chapter_label_mode: 'labeled_number',
    chapter_heading_style: 'ornamental',
    chapter_heading_ornament_asset: 'vine-rule',
    chapter_heading_ornament_position: 'above',
  }],
  ['art below', { chapter_heading_ornament_asset: 'vine-rule', chapter_heading_ornament_position: 'below' }],
  ['art behind', { chapter_heading_ornament_asset: 'vine-rule', chapter_heading_ornament_position: 'behind' }],
  ['same page, drop cap, lead-in', {
    chapter_start: 'same_page',
    drop_cap: { mode: 'typographic', lines: 3, gap_mm: 1 },
    opening_lead_in: 'words',
  }],
  ['scene art, heads off, page numbers top outer', {
    scene_break_asset: 'vine-rule',
    running_headers: false,
    page_number_position: 'top_outer',
  }],
  ['page numbers none with running headers', {
    running_headers: true,
    page_number_position: 'none',
  }],
  ['contents and end page, right to left', {
    toc: { ...base().toc, enabled: true },
    include_end_page: true,
    include_title_page: false,
    page_direction: 'rtl',
    text_direction: 'rtl',
  }],
];

/** Calls every `onClick` found on an element in the tree, the way a click on that element would. */
function clickEveryPart(node: ReactNode): void {
  if (Array.isArray(node)) {
    for (const child of node) clickEveryPart(child);
    return;
  }
  if (!isValidElement(node)) return;
  const props = node.props as { onClick?: unknown; children?: ReactNode };
  if (typeof props.onClick === 'function') (props.onClick as () => void)();
  clickEveryPart(props.children);
}

function drawnLinks(view: BookPreviewTab, values: BookOptionsFormValues, phone: boolean) {
  const clicked = new Set<BookPreviewLink>();
  const res = renderBookOptionsPreview({
    ctx: {
      view,
      sectionId: 'openings',
      values,
      box: phone ? { w: 330, h: 300 } : { w: 560, h: 420 },
      phone,
      activePart: null,
      isLinked: () => false,
      onPartClick: (part) => clicked.add(part),
      partClick: (part) => () => clicked.add(part),
      linkPartProps: (part) => ({
        'data-part': part,
        'data-link': part,
        onClick: () => clicked.add(part),
      }),
    },
    bounds,
    effectiveChapterBreakSpaceMm: 12,
    defaultChapterLabel: { before: 'Chapter ', after: '' },
    defaultTocTitle: 'Contents',
    titlePageLines: null,
    tocPreview: [{ level: 1, title: 'One', page: 1 }] as never,
    headingArtUrl: 'blob:art',
    headingAspect: 3,
    sceneArtUrl: 'blob:scene',
    sceneAspect: 3,
    t: (k) => k,
    locale: 'en',
  });
  clickEveryPart(res.figure);
  const html = renderToStaticMarkup(createElement(Fragment, null, res.figure));
  const shown = new Set([...html.matchAll(/data-link="([^"]+)"/g)].map((m) => m[1] as BookPreviewLink));
  return { clicked, shown };
}

describe('Book Options preview links', () => {
  it('leads every part a preview draws to a field the sheet renders, in every view and state', () => {
    const problems: string[] = [];
    let parts = 0;
    for (const ornaments of [[], ['vine-rule']] as const) {
      const sections = sectionsFor(ornaments);
      for (const [name, patch] of STATES) {
        const values = { ...base(), ...patch };
        const rendered = new Set<string>();
        walkShownFields(sections, values, ({ field, shown }) => {
          if (shown) rendered.add(field.id);
        });
        for (const view of VIEWS) {
          for (const phone of [false, true]) {
            const { clicked, shown } = drawnLinks(view, values, phone);
            const where = `${name} / ${view}${phone ? ' / phone' : ''} / ${ornaments.length} ornaments`;
            for (const link of shown) {
              if (!clicked.has(link)) problems.push(`${where}: "${link}" is drawn as a link but no click leads anywhere`);
            }
            for (const link of new Set([...shown, ...clicked])) {
              parts += 1;
              const owner = findPartOwner(sections, values, link);
              if (!owner) problems.push(`${where}: "${link}" has no field`);
              else if (!rendered.has(owner.field.id)) {
                problems.push(`${where}: "${link}" leads to hidden field ${owner.field.id}`);
              }
            }
          }
        }
      }
    }
    expect(problems).toEqual([]);
    expect(parts).toBeGreaterThan(100);
  });
});
