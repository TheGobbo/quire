// @vitest-environment happy-dom
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { AddedPage, LayoutSpec, PageOrnamentSpec, VolumeSettingsView } from '@/client/types';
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
  ornamentPatch,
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
  /** Whether that artwork loads. */
  artworkPrints?: boolean;
  addedPage?: AddedPage;
  layout?: Partial<LayoutSpec>;
  t?: Translate;
}

function makeSections(
  target: PageDesignTarget,
  {
    hasArtwork = false, artworkPrints = hasArtwork, addedPage = SAMPLE_ADDED_PAGE, layout, t = english,
  }: SampleSections = {},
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
    artworkPrints,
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
    artworkPrints,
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
        'height_mm', 'opacity', 'gap_mm', 'zoom', 'offset_x', 'offset_y',
      ]);
    }
  });

  it('keeps every range of the page artwork and of the page ornament in one map', () => {
    const { page_artwork, page_ornament } = TEST_CONTRACT_BOUNDS;
    expect(SAMPLE_BOUNDS).toEqual({ ...page_artwork, ...page_ornament });
    expect(Object.keys(SAMPLE_BOUNDS))
      .toHaveLength(Object.keys(page_artwork).length + Object.keys(page_ornament).length);
  });

  it('sends only the ornament settings that a row changed', () => {
    const { values } = makeSections(DIVIDER);
    const { divider_ornament: before } = values;
    expect(ornamentPatch(values, {})).toBeNull();
    expect(ornamentPatch(values, { divider_ornament: { ...before } })).toBeNull();
    expect(ornamentPatch(values, { divider_ornament: { ...before, gap_mm: 9, show_rule: false } }))
      .toEqual({ divider_ornament: { gap_mm: 9, show_rule: false } });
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
      // A page holds its ornament as one setting, and each row edits a member of it.
      (edited[section.id] ??= new Set()).add(field.id.split('.')[0]);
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

describe('the words of a page with artwork', () => {
  const EPIGRAPH: AddedPage = { ...SAMPLE_ADDED_PAGE, kind: 'epigraph' };
  const wordsOf = (target: PageDesignTarget, sample: SampleSections) => {
    const { sections, values } = makeSections(target, { addedPage: EPIGRAPH, ...sample });
    const text = sections.find(({ id }) => id === 'text')!;
    const note = text.after?.(values) as { props?: { children?: string } } | null;
    const off: string[] = [];
    walkSectionFields([text], ({ field }) => {
      const shown = !field.show || field.show(values);
      if (shown && 'off' in field && field.off?.(values)) off.push(field.id);
    });
    return { note: note?.props?.children?.trim(), off };
  };

  it.each(TARGETS)('go off under it only while it prints: $kind', (target) => {
    const covered = wordsOf(target, { hasArtwork: true });
    expect(covered.note).toBeTruthy();
    const damaged = wordsOf(target, { hasArtwork: true, artworkPrints: false });
    expect(damaged).toEqual(wordsOf(target, {}));
    expect(damaged.note).toBe('');
  });

  it('turn off the fields that artwork replaces', () => {
    const off = (target: PageDesignTarget) => wordsOf(target, { hasArtwork: true }).off;
    expect(off({ kind: 'end_page' })).toEqual(['endTitle', 'endSubtitle']);
    expect(off({ kind: 'added_page', id: EPIGRAPH.id })).toEqual(['addedText', 'addedSource']);
  });
});

describe('the Ornament section of a divider page', () => {
  const ornament = (settings: Partial<PageOrnamentSpec>): Partial<LayoutSpec> => ({
    divider_ornament: { ...makeTestVolumeSettings().layout.divider_ornament, ...settings },
  });

  it('says that it styles every typographic divider, whatever the page shows', () => {
    for (const hasArtwork of [false, true]) {
      expect(drawOrnament({ hasArtwork }).byId('page-design-ornament-scope')!.textContent)
        .toMatch(/every typographic divider page in this book/);
    }
  });

  it('turns every row off under one reason while full-page artwork replaces the divider', () => {
    for (const layout of [
      {},
      ornament({ asset: 'vine', position: 'above' }),
      ornament({ asset: 'vine', position: 'behind', show_rule: false }),
    ]) {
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

  it('keeps the whole section on while the page has artwork that does not load', () => {
    for (const layout of [{}, ornament({ asset: 'vine', position: 'above' })]) {
      const damaged = drawOrnament({ hasArtwork: true, artworkPrints: false, layout });
      expect(damaged.byId('page-design-ornament-reason')).toBeNull();
      expect(damaged.section.reset).toBeDefined();
      const plain = drawOrnament({ layout }).enabled();
      expect(plain.length).toBeGreaterThan(0);
      expect(damaged.enabled().map((el) => el.outerHTML)).toEqual(plain.map((el) => el.outerHTML));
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
      ornament({ show_rule: false }),
      ornament({ asset: 'vine', position: 'behind', show_rule: false }),
    ]) {
      const { byId } = drawOrnament({ layout });
      expect(byId('input-divider-ornament-gap')!.matches(':disabled')).toBe(true);
      expect(byId('page-design-gap-reason')!.textContent).toBe('Title only');
    }
  });
});
