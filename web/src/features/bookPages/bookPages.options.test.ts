// @vitest-environment happy-dom
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { AddedPage, LayoutSpec, VolumeSettingsView } from '@/client/types';
import { DEFAULT_PAGE_FRAMING } from '@/features/panels/artworkFraming';
import { createTranslator, type Translate } from '@/i18n';
import { testCatalogs } from '@/i18n/testCatalogs';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import type { PageDesignTarget } from '@/state/store/types';
import { QOptionsSheet, walkSectionFields } from '@/ui/options';
import {
  verifyOptionsBounds,
  verifyOptionsHelp,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import {
  BOOK_PAGES_RESET_FIELDS,
  bookPagesBounds,
  type BookPagesFormValues,
  buildBookPagesSections,
} from './bookPages.options';
import type { BookPagesView } from './bookPagesModel';

const english = createTranslator('en', null).t;
const SAMPLE_BOUNDS = bookPagesBounds(TEST_CONTRACT_BOUNDS);

const SAMPLE_ADDED_PAGE: AddedPage = {
  id: 'dedication-1',
  kind: 'dedication',
  position: { slot: 'after_title' },
  starts_on: 'recto',
  name: 'Dedication',
  heading: null,
  text: 'For the reader.',
  source: null,
  asset_id: null,
  framing: { ...DEFAULT_PAGE_FRAMING },
  list_in_contents: false,
  enabled: true,
};

const DIVIDER: PageDesignTarget = { kind: 'divider_page', nodeId: 1, title: 'Part I' };
const TARGETS: readonly PageDesignTarget[] = [
  { kind: 'title_page' },
  DIVIDER,
  { kind: 'end_page' },
  { kind: 'added_page', id: 'dedication-1' },
];
/** Rows whose label alone says what they set. */
const SELF_EVIDENT = ['addedKind', 'addedPosition', 'addedListInContents'];

interface SampleSections {
  hasArtwork?: boolean;
  addedPage?: AddedPage;
  layout?: Partial<LayoutSpec>;
  t?: Translate;
}

function makeSections(
  target: PageDesignTarget,
  { hasArtwork = false, addedPage = SAMPLE_ADDED_PAGE, layout, t = english }: SampleSections = {},
) {
  const activeAddedPage = target.kind === 'added_page' ? addedPage : null;
  const settings = makeTestVolumeSettings();
  const volumeSettings: VolumeSettingsView = {
    ...settings,
    title: 'The Canterville Ghost',
    author_line: 'Oscar Wilde',
    end_page_lines: { title: 'The End', default_title: 'The End' },
    layout: { ...settings.layout, ...layout },
  };
  const values: BookPagesFormValues = {
    ...volumeSettings.layout,
    targetKind: target.kind,
    hasArtwork,
    fit: 'contain',
    rotation: DEFAULT_PAGE_FRAMING.rotation,
    zoom: 1,
    offset_x: 0,
    offset_y: 0,
    addedKind: activeAddedPage?.kind ?? 'dedication',
    addedPosition: 'after_title',
    addedStartsOn: activeAddedPage?.starts_on ?? 'recto',
    addedListInContents: activeAddedPage?.list_in_contents ?? false,
  };
  const sections = buildBookPagesSections({
    activeTarget: target,
    activeAddedPage,
    volumeSettings,
    bookPages: [],
    addedPages: [addedPage],
    images: [],
    savedPageAssets: [],
    ornaments: ['vine'],
    bounds: TEST_CONTRACT_BOUNDS,
    textDrafts: {
      title: 'The Canterville Ghost',
      subtitle: '',
      author: 'Oscar Wilde',
      dividerTitle: 'Part I',
      endTitle: '',
      endSubtitle: '',
      addedName: addedPage.name,
      addedText: addedPage.text ?? '',
      addedSource: '',
    },
    textError: null,
    onRegisterInput: () => {},
    currentAssetId: hasArtwork ? 'title-art.png' : null,
    currentFraming: { ...DEFAULT_PAGE_FRAMING },
    artworkDiagnostic: null,
    frameBoundHit: null,
    canPanX: true,
    canPanY: true,
    uploading: false,
    t,
    onTextChange: () => {},
    onCommitText: async () => true,
    onAssignArtwork: () => {},
    onTriggerUpload: () => {},
    onChangeFramingImmediate: () => {},
    onChangeFramingDebounced: () => {},
    onResetFraming: () => {},
    onUpdateAddedPage: () => {},
    onMoveAddedPage: () => {},
    onRequestRemoveAddedPage: () => {},
    onManageOrnaments: () => {},
    ornamentReset: { atDefaults: false, onReset: () => {} },
  });
  return { sections, values };
}

/** The Ornament section of a divider page as it is drawn. */
function drawOrnament(sample?: SampleSections) {
  const { sections, values } = makeSections(DIVIDER, sample);
  const section = sections.find(({ id }) => id === 'ornament')!;
  const host = document.createElement('div');
  host.innerHTML = renderToStaticMarkup(
    createElement(QOptionsSheet<BookPagesFormValues, never, BookPagesView>, {
      section, values, bounds: SAMPLE_BOUNDS, onChange: () => {},
    }),
  );
  return {
    section,
    byId: (id: string) => host.querySelector(`[data-testid="${id}"]`),
    /** Every control in the section that still takes input. */
    enabled: () =>
      [...host.querySelectorAll('input, button, [role="combobox"], [role="switch"]')]
        .filter((el) => !el.matches(':disabled, [aria-disabled="true"]')),
  };
}

describe('Book Pages options definition contracts', () => {
  it('passes structure and core bounds invariants across every target kind', () => {
    for (const target of TARGETS) {
      const { sections, values } = makeSections(target, { hasArtwork: true });
      expect(verifyOptionsStructure(sections, values)).toEqual([]);
      const boundsCheck = verifyOptionsBounds(sections, SAMPLE_BOUNDS);
      expect(boundsCheck.violations).toEqual([]);
      expect(boundsCheck.boundKeys).toEqual([
        'divider_ornament_height_mm', 'divider_ornament_opacity', 'divider_ornament_gap_mm',
        'zoom', 'offset_x', 'offset_y',
      ]);
    }
  });

  it('keeps every range of the book layout and of the page artwork in one map', () => {
    const { layout, page_artwork } = TEST_CONTRACT_BOUNDS;
    expect(SAMPLE_BOUNDS).toMatchObject(layout);
    expect(SAMPLE_BOUNDS).toMatchObject(page_artwork);
  });

  it.each(testCatalogs)('explains every control, naming no select option, in $locale', ({ i18n }) => {
    for (const target of TARGETS) {
      for (const hasArtwork of [false, true]) {
        const { sections, values } = makeSections(target, { hasArtwork, t: i18n.t });
        expect(verifyOptionsHelp(sections, values, SELF_EVIDENT)).toEqual([]);
      }
    }
  });

  it('offers the Ornament section on divider pages only', () => {
    const shown = TARGETS.map((target) => {
      const { sections, values } = makeSections(target);
      return sections.filter((s) => !s.show || s.show(values)).map((s) => s.id);
    });
    expect(shown).toEqual([
      ['text', 'artwork', 'placement'],
      ['text', 'ornament', 'artwork', 'placement'],
      ['text', 'artwork', 'placement'],
      ['text', 'artwork', 'placement'],
    ]);
  });

  it('resets exactly the settings a section edits', () => {
    const edited: Record<string, Set<string>> = {};
    walkSectionFields(makeSections(DIVIDER).sections, ({ field, section }) => {
      if (!section.reset || field.control === 'info') return;
      (edited[section.id] ??= new Set()).add(field.id);
    });
    const reset = Object.entries(BOOK_PAGES_RESET_FIELDS)
      .map(([id, fields]) => [id, new Set(fields.typography)]);
    expect(edited).toEqual(Object.fromEntries(reset));
  });

  it('uses the book title as fallback text for an untitled Half-Title page without showing an empty-page note', () => {
    const halfTitle: AddedPage = {
      ...SAMPLE_ADDED_PAGE,
      id: 'half-title-1',
      kind: 'half_title',
      name: 'Half-title',
      text: null,
    };
    const { sections } = makeSections(
      { kind: 'added_page', id: halfTitle.id },
      { addedPage: halfTitle },
    );
    const textSec = sections.find((s) => s.id === 'text')!;
    const afterEl = textSec.after?.({} as BookPagesFormValues) as { props?: { children?: string } } | null;
    expect(afterEl?.props?.children).toBe('\u00a0');
    const addedTextField = textSec.items.find((f) => 'id' in f && f.id === 'addedText');
    expect(addedTextField && 'render' in addedTextField).toBe(true);
    if (addedTextField && 'render' in addedTextField && addedTextField.render) {
      const rendered = addedTextField.render({
        values: {} as BookPagesFormValues,
        disabled: false,
        onChange: () => {},
        linkAttrs: () => ({}),
      }) as { props?: { placeholder?: string } };
      expect(rendered.props?.placeholder).toBe('The Canterville Ghost');
    }
  });
});

describe('the Ornament section of a divider page', () => {
  const vine = { divider_ornament_asset: 'vine' } as const;

  it('says that it styles every typographic divider, whatever the page shows', () => {
    for (const hasArtwork of [false, true]) {
      expect(drawOrnament({ hasArtwork }).byId('page-design-ornament-scope')!.textContent)
        .toMatch(/every typographic divider page in this book/);
    }
  });

  it('turns every row off under one reason while full-page artwork replaces the divider', () => {
    for (const layout of [
      {},
      { ...vine, divider_ornament_position: 'above' },
      { ...vine, divider_ornament_position: 'behind', divider_show_rule: false },
    ] as const) {
      const { section, byId, enabled } = drawOrnament({ hasArtwork: true, layout });
      expect(enabled()).toEqual([]);
      expect(byId('page-design-ornament-reason')!.textContent)
        .toBe('Artwork replaces the typographic text on this page');
      for (const other of [
        'page-design-gap-reason',
        'book-pages-reason-divider-ornament',
        'book-pages-reason-ornament-opacity',
      ]) {
        expect(byId(other), other).toBeNull();
      }
      expect(section.reset).toBeUndefined();
    }
  });

  it('keeps the rule and the gap of a divider without an ornament, and asks for one to size it', () => {
    const { byId, section } = drawOrnament();
    const off = (id: string) => byId(id)!.matches(':disabled, [aria-disabled="true"]');
    expect(off('switch-divider-rule')).toBe(false);
    expect(off('input-divider-ornament-gap')).toBe(false);
    expect(off('input-divider-ornament-height')).toBe(true);
    expect(byId('book-pages-reason-divider-ornament')!.textContent).toBe('Pick art to adjust');
    expect(byId('page-design-gap-reason')).toBeNull();
    expect(section.reset).toBeDefined();
  });

  it('says why the gap changes nothing when the title prints alone', () => {
    for (const layout of [
      { divider_show_rule: false },
      { ...vine, divider_ornament_position: 'behind', divider_show_rule: false },
    ] as const) {
      const { byId } = drawOrnament({ layout });
      expect(byId('input-divider-ornament-gap')!.matches(':disabled')).toBe(true);
      expect(byId('page-design-gap-reason')!.textContent).toBe('Title only');
    }
  });
});
