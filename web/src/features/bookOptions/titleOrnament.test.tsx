// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, onTestFinished } from 'vitest';
import type { ChapterHeadingOrnamentPosition, LayoutSpec } from '@/client/types';
import { createTranslator } from '@/i18n';
import {
  makeTestImageDiagnostic,
  makeTestVolumeSettings,
  TEST_CONTRACT_BOUNDS,
} from '@/state/store/testFixtures';
import { setInputValue } from '@/state/store/testHarness';
import { QOptionsField } from '@/ui/options/QOptionsField';
import {
  BEHIND_START_OPACITY,
  ornamentPositionPatch,
  titleOrnamentField,
  type TitleOrnamentContext,
} from './titleOrnament';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { t } = createTranslator('en', null);
const bounds = TEST_CONTRACT_BOUNDS.layout;

const IDS = {
  chapter_heading_ornament: {
    row: 'heading-ornament',
    dpi: 'book-opt-heading-ornament-dpi',
    library: 'book-options-add-heading-ornament',
    emptyCue: { id: 'book-options-add-heading-ornament', text: 'Add in Assets' },
    pickReason: 'book-opt-reason-heading-ornament',
    opacityReason: 'book-opt-reason-ornament-opacity',
  },
  divider_ornament: {
    row: 'divider-ornament',
    dpi: 'book-pages-divider-ornament-dpi',
    library: 'book-pages-manage-ornaments',
    emptyCue: { id: 'book-pages-reason-no-ornaments', text: 'None added yet.' },
    pickReason: 'book-pages-reason-divider-ornament',
    opacityReason: 'book-pages-reason-ornament-opacity',
  },
} as const;

describe.each(['chapter_heading_ornament', 'divider_ornament'] as const)('%s rows', (role) => {
  const ids = IDS[role];
  const layout = (
    asset: string | null = 'vine',
    position: ChapterHeadingOrnamentPosition = 'below',
    opacity = 1,
  ): LayoutSpec => ({
    ...makeTestVolumeSettings().layout,
    [`${role}_asset`]: asset,
    [`${role}_position`]: position,
    [`${role}_opacity`]: opacity,
  });

  const fieldFor = (context: Partial<TitleOrnamentContext<never>> = {}) =>
    titleOrnamentField({
      role, bounds, ornaments: ['vine'], artworkDiagnostics: [], t, onOpenAssets: () => {}, ...context,
    });
  const find = (host: HTMLElement) => (id: string) =>
    host.querySelector<HTMLInputElement>(`[data-testid="${id}"]`);

  function draw(values: LayoutSpec, context?: Partial<TitleOrnamentContext<never>>) {
    const host = document.createElement('div');
    host.innerHTML = renderToStaticMarkup(
      <QOptionsField field={fieldFor(context)} values={values} bounds={bounds} onChange={() => {}} />,
    );
    return find(host);
  }

  it('fades full-strength art when it first moves behind the title', () => {
    expect(ornamentPositionPatch(role, 'behind', layout(), bounds)).toEqual({
      [`${role}_position`]: 'behind',
      [`${role}_opacity`]: BEHIND_START_OPACITY,
    });
  });

  it('keeps a chosen opacity and never touches it for above or below', () => {
    expect(ornamentPositionPatch(role, 'behind', layout('vine', 'below', 0.55), bounds)).toEqual({
      [`${role}_position`]: 'behind',
    });
    for (const position of ['above', 'below'] as const) {
      for (const opacity of [0.3, 1]) {
        expect(
          ornamentPositionPatch(role, position, layout('vine', 'behind', opacity), bounds),
        ).toEqual({ [`${role}_position`]: position });
      }
    }
  });

  it('starts inside the core opacity bounds', () => {
    const { min, max } = bounds[`${role}_opacity`];
    expect(BEHIND_START_OPACITY).toBeGreaterThanOrEqual(min);
    expect(BEHIND_START_OPACITY).toBeLessThanOrEqual(max);
  });

  it('shows its own height and opacity and keeps each in its own core range', () => {
    const own = {
      ...bounds,
      [`${role}_height_mm`]: { min: 5, max: 41, default: 9 },
      [`${role}_opacity`]: { min: 0.2, max: 0.9, default: 0.9 },
    };
    const values = { ...layout('vine', 'behind', 0.45), [`${role}_height_mm`]: 17 };
    const changes: Partial<LayoutSpec>[] = [];
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    onTestFinished(() => {
      act(() => root.unmount());
      host.remove();
    });
    act(() => root.render(
      <QOptionsField
        field={fieldFor({ bounds: own })}
        values={values}
        bounds={own}
        onChange={(change) => changes.push(change)}
      />,
    ));
    const input = (name: string) => find(host)(`input-${ids.row}-${name}`)!;
    expect([input('height').value, input('opacity').value]).toEqual(['17', '45']);
    const type = (name: string, text: string) => act(() => {
      input(name).focus();
      setInputValue(input(name), text);
      input(name).blur();
    });
    type('height', '1');
    type('height', '500');
    type('opacity', '1');
    type('opacity', '500');
    expect(changes).toEqual([
      { [`${role}_height_mm`]: 5 },
      { [`${role}_height_mm`]: 41 },
      { [`${role}_opacity`]: 0.2 },
      { [`${role}_opacity`]: 0.9 },
    ]);
  });

  it('says once what its rows wait for, an ornament to add or one to pick', () => {
    const cues = (values: LayoutSpec, ornaments: string[]) => {
      const byId = draw(values, { ornaments });
      const text = [ids.emptyCue.id, ids.pickReason].flatMap((id) => byId(id)?.textContent ?? []);
      return { off: byId(`input-${ids.row}-height`)!.disabled, text };
    };
    expect(cues(layout(null), [])).toEqual({ off: true, text: [ids.emptyCue.text] });
    expect(cues(layout(null), ['vine'])).toEqual({ off: true, text: ['Pick art to adjust'] });
    for (const ornaments of [[], ['vine']]) {
      expect(cues(layout(), ornaments)).toEqual({ off: false, text: [] });
    }
  });

  it('offers opacity only behind the title and says why elsewhere', () => {
    for (const position of ['above', 'below'] as const) {
      const byId = draw(layout('vine', position));
      expect(byId(`input-${ids.row}-opacity`)!.disabled).toBe(true);
      expect(byId(ids.opacityReason)!.textContent).toBe('Behind only');
    }
    const behind = draw(layout('vine', 'behind'));
    expect(behind(`input-${ids.row}-opacity`)!.disabled).toBe(false);
    expect(behind(ids.opacityReason)).toBeNull();
  });

  it('warns about the resolution of the picked image in this place only', () => {
    const low = { severity: 'low', effective_dpi: 172.4 } as const;
    const other = role === 'divider_ornament' ? 'chapter_heading_ornament' : 'divider_ornament';
    const artworkDiagnostics = [
      makeTestImageDiagnostic({ ...low, role: other, asset_id: 'vine' }),
      makeTestImageDiagnostic({ ...low, role, asset_id: 'rose' }),
    ];
    expect(draw(layout(), { artworkDiagnostics })(ids.dpi)).toBeNull();
    const own = makeTestImageDiagnostic({ ...low, role, asset_id: 'vine' });
    expect(draw(layout(), { artworkDiagnostics: [...artworkDiagnostics, own] })(ids.dpi)!.textContent)
      .toBe('172 DPI');
    expect(draw(layout(null), { artworkDiagnostics: [own] })(ids.dpi)).toBeNull();
  });

  it('disables every row and the library shortcut while the place is off, with one reason', () => {
    const byId = draw(layout('vine', 'behind'), {
      ornaments: [],
      off: () => ({ text: 'Replaced', testId: 'why' }),
    });
    expect(byId('why')!.textContent).toBe('Replaced');
    for (const id of [`select-${ids.row}`, `input-${ids.row}-height`, `input-${ids.row}-opacity`]) {
      expect(byId(id)!.disabled, id).toBe(true);
    }
    expect(byId(ids.opacityReason)).toBeNull();
    const library = byId(ids.library);
    if (library) expect(library.matches(':disabled, [aria-disabled="true"]')).toBe(true);
  });
});

describe('the way to the ornament library', () => {
  const shows = (role: 'chapter_heading_ornament' | 'divider_ornament', ornaments: string[]) => {
    const field = titleOrnamentField({
      role, bounds, ornaments, artworkDiagnostics: [], t, onOpenAssets: () => {},
    });
    const html = renderToStaticMarkup(
      <QOptionsField field={field} values={makeTestVolumeSettings().layout} onChange={() => {}} />,
    );
    return html.includes(IDS[role].library);
  };

  it('stays beside the divider ornament, and shows for the chapter heading only with nothing to pick', () => {
    expect(shows('divider_ornament', [])).toBe(true);
    expect(shows('divider_ornament', ['vine'])).toBe(true);
    expect(shows('chapter_heading_ornament', [])).toBe(true);
    expect(shows('chapter_heading_ornament', ['vine'])).toBe(false);
  });
});
