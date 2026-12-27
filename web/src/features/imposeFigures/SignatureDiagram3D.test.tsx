// @vitest-environment happy-dom
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { SignatureDiagram3D, type SignatureDiagram3DProps } from './SignatureDiagram3D';

function diagram(sigCount: number, props: Partial<SignatureDiagram3DProps> = {}) {
  const host = document.createElement('div');
  host.innerHTML = renderToStaticMarkup(
    <I18nProvider initialLocale="en">
      <SignatureDiagram3D
        pageDirection="ltr"
        sigCount={sigCount}
        sheetsPerSig={4}
        totalSheets={sigCount * 4}
        format="folio"
        pagesPerSheet={4}
        spineFoldLayers={1}
        gatheringMode="uniform"
        {...props}
      />
    </I18nProvider>,
  );
  return host.querySelector('svg')!;
}

describe('upright spine viewed from outside the book', () => {
  it.each([3, 7, 9, 30])('keeps the covers, gap and sheet counts together for %i signatures', (count) => {
    const sheets = [...Array<number>(count - 1).fill(4), 3];
    for (const pageDirection of ['ltr', 'rtl'] as const) {
      const svg = diagram(count, {
        pageDirection,
        gatheringMode: 'balanced',
        sheetsPerSigList: sheets,
        totalSheets: count * 4 - 1,
      });
      const spine = svg.querySelector('[data-rib-bifolia]')!;
      const labels = [...spine.querySelectorAll('text')]
        .sort((a, b) => Number(a.getAttribute('x')) - Number(b.getAttribute('x')))
        .map((t) => t.textContent);
      const sizes = spine.getAttribute('data-rib-bifolia')!.split(',').map(Number);
      // Read from the front cover towards the back, regardless of the camera's left and right.
      if (pageDirection === 'ltr') labels.reverse();
      const order = labels.filter((label) => label !== '···').map((label) => Number(label!.slice(1)));
      expect(order[0]).toBe(1);
      expect(order.at(-1)).toBe(count);
      expect(order).toEqual([...order].sort((a, b) => a - b));
      expect(sizes).toEqual(order.map((n) => sheets[n - 1]));
      expect(labels.indexOf('···')).toBe(order.length < count ? labels.length - 2 : -1);
    }
  });

  it.each(['ltr', 'rtl'] as const)('positions marks by signature number across the gap in %s', (pageDirection) => {
    const marks = (first: number, step: number, obscuredSignatures: number[] = []) => {
      const svg = diagram(9, {
        pageDirection,
        collationLayout: { spine_height_mm: 100, first_centre_mm: first, step_mm: step, bar_height_mm: 3 },
        obscuredSignatures,
      });
      const paths = [...svg.querySelectorAll('[data-rib-bifolia] [data-link="collation"]')].map((p) => p.getAttribute('d'));
      return {
        first: svg.querySelector('[data-testid="impose-preview-sig-collation"]')?.getAttribute('d'),
        spine: paths,
      };
    };
    // Both layouts put S9 at 40 mm from the tail, even though S6 to S8 are out of view.
    const a = marks(88, 6);
    const b = marks(72, 4);
    expect(a.spine).toHaveLength(6);
    expect(b.spine.at(-1)).toBe(a.spine.at(-1));
    expect(b.spine[0]).not.toBe(a.spine[0]);
    expect(b.first).not.toBe(a.first);
    const cut = marks(88, 6, [1, 9]);
    expect(cut.first).toBeUndefined();
    expect(cut.spine).toEqual(a.spine.slice(1, -1));
  });
});

const y = (el: Element) => Number(el.getAttribute('cy'));
const kettle = (svg: Element, end: 'head' | 'tail') =>
  y(svg.querySelector(`[data-testid="impose-preview-kettle-${end}"] circle`)!);
const innerHoles = (svg: Element) =>
  Array.from(svg.querySelectorAll('[data-link="sewing"] > g:not([data-testid]) > circle'), y);

describe('3D signature sewing', () => {
  it.each([1, 3])('projects the printed inset and tape onto %i gathering(s)', (sigs) => {
    const wide = diagram(sigs, { sewingLayout: { spine_height_mm: 100, station_centres_mm: [10, 50, 90], tape_width_mm: 0 } });
    const tight = diagram(sigs, { sewingLayout: { spine_height_mm: 100, station_centres_mm: [40, 50, 60], tape_width_mm: 12 } });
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
    const centres = innerHoles(diagram(1, { sewingLayout: { ...layout, tape_width_mm: 0 } }));
    const pairs = innerHoles(diagram(1, { sewingLayout: { ...layout, tape_width_mm: 1 } }));
    expect(pairs).toHaveLength(8);
    centres.forEach((centre, i) => {
      const [above, below] = pairs.slice(i * 2, i * 2 + 2);
      expect((above + below) / 2).toBeCloseTo(centre);
      expect(above).toBeLessThan(below);
      if (i > 0) expect(below).toBeLessThan(pairs[i * 2 - 2]);
    });
  });

  it.each([null, undefined])('omits stitches and their hit targets when the layout is %s', (layout) => {
    const svg = diagram(3, { sewingLayout: layout });
    expect(svg.hasAttribute('data-sewing-margin')).toBe(false);
    expect(svg.hasAttribute('data-sewing-tape')).toBe(false);
    expect(svg.querySelector('[data-link="sewing"]')).toBeNull();
    expect(svg.querySelector('[data-testid="impose-preview-kettle-tail"]')).toBeNull();
  });
});
