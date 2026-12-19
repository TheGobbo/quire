// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { SewingLayout } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { SignatureDiagram3D } from './SignatureDiagram3D';

function diagram(sigCount: number, sewingLayout?: SewingLayout | null) {
  const host = document.createElement('div');
  host.innerHTML = renderToStaticMarkup(
    <I18nProvider initialLocale="en">
      <SignatureDiagram3D
        sigCount={sigCount}
        sheetsPerSig={4}
        totalSheets={sigCount * 4}
        format="folio"
        pagesPerSheet={4}
        spineFoldLayers={1}
        gatheringMode="uniform"
        collationMarks={false}
        sewingLayout={sewingLayout}
      />
    </I18nProvider>,
  );
  return host.querySelector('svg')!;
}

const y = (el: Element) => Number(el.getAttribute('cy'));
const kettle = (svg: Element, end: 'head' | 'tail') =>
  y(svg.querySelector(`[data-testid="impose-preview-kettle-${end}"] circle`)!);
const innerHoles = (svg: Element) =>
  Array.from(svg.querySelectorAll('[data-link="sewing"] > g:not([data-testid]) > circle'), y);

describe('3D signature sewing', () => {
  it.each([1, 3])('projects the printed inset and tape onto %i gathering(s)', (sigs) => {
    const wide = diagram(sigs, { spine_height_mm: 100, station_centres_mm: [10, 50, 90], tape_width_mm: 0 });
    const tight = diagram(sigs, { spine_height_mm: 100, station_centres_mm: [40, 50, 60], tape_width_mm: 12 });
    // Measure the scale from the same camera at two different end insets.
    const scale = (kettle(wide, 'tail') - kettle(wide, 'head')) / 80;
    expect(scale).toBeGreaterThan(0);
    expect(kettle(tight, 'tail') - kettle(tight, 'head')).toBeCloseTo(20 * scale);
    expect(tight.getAttribute('data-sewing-margin')).toBe('40');
    expect(tight.getAttribute('data-sewing-tape')).toBe('12');
    expect(tight.querySelectorAll('[data-testid="impose-preview-sewing-tape"]')).toHaveLength(1);
    expect(wide.querySelector('[data-testid="impose-preview-sewing-tape"]')).toBeNull();

    // Every inner station in the fan and on each bookblock rib has one hole or a centred pair.
    const single = innerHoles(wide);
    const pairs = innerHoles(tight);
    expect(single).toHaveLength(sigs === 1 ? 1 : sigs + 1);
    expect(pairs).toHaveLength(single.length * 2);
    single.forEach((centre, i) => {
      expect(pairs[i * 2]).toBeCloseTo(centre - 6 * scale);
      expect(pairs[i * 2 + 1]).toBeCloseTo(centre + 6 * scale);
    });
  });

  it('keeps tiny tapes centred and in order even when a wider pair would cross its neighbour', () => {
    const layout = { spine_height_mm: 130, station_centres_mm: [60, 62, 64, 66, 68, 70] };
    const centres = innerHoles(diagram(1, { ...layout, tape_width_mm: 0 }));
    const pairs = innerHoles(diagram(1, { ...layout, tape_width_mm: 1 }));
    expect(pairs).toHaveLength(8);
    centres.forEach((centre, i) => {
      const [above, below] = pairs.slice(i * 2, i * 2 + 2);
      expect((above + below) / 2).toBeCloseTo(centre);
      expect(above).toBeLessThan(below);
      if (i > 0) expect(below).toBeLessThan(pairs[i * 2 - 2]);
    });
  });

  it.each([null, undefined])('omits stitches and their hit targets when the layout is %s', (layout) => {
    const svg = diagram(3, layout);
    expect(svg.hasAttribute('data-sewing-margin')).toBe(false);
    expect(svg.hasAttribute('data-sewing-tape')).toBe(false);
    expect(svg.querySelector('[data-link="sewing"]')).toBeNull();
    expect(svg.querySelector('[data-testid="impose-preview-kettle-tail"]')).toBeNull();
  });
});
