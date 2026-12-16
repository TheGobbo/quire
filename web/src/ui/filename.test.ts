import { expect, it } from 'vitest';
import { filenameEdges, fitFilename } from './filename';

function compact(names: string[], width: number, fixed = false) {
  const edges = filenameEdges(names);
  return names.map((name) => fitFilename(name, edges.get(name)!, width, (text) => text.length, fixed) ?? name);
}

it('preserves the identifying ends of files and archive entries at whole graphemes', () => {
  const segmenter = new Intl.Segmenter();
  for (const glyph of ['A', 'e\u0301', '🧑🏿‍🎨', '🇧🇷', 'شَ', 'क्ष']) {
    for (const suffix of ['', '.ttf', '.v3.tar.gz']) {
      const name = '目录/' + glyph.repeat(80) + suffix;
      const [shown] = compact([name], 40);
      const [head, tail] = shown.split('…');
      expect(shown).toHaveLength(head.length + tail.length + 1);
      expect(head.length).toBeGreaterThan(0);
      expect(tail.length).toBeGreaterThan(0);
      expect(name.startsWith(head) && name.endsWith(tail)).toBe(true);
      const offsets = Array.from(segmenter.segment(name), ({ index }) => index);
      expect(offsets).toContain(head.length);
      expect(offsets).toContain(name.length - tail.length);
      expect(shown.length).toBeLessThanOrEqual(40);
    }
  }
});

it('keeps distinguishing words in view, including in rows too narrow for a single cut', () => {
  const versions = ['North', 'South', 'East', 'West'];
  const names = versions.map((v) => `01-edition-plate-${v}-proof-2026-v3.png`);
  for (const fixed of [false, true]) {
    for (const width of [17, 24, 31]) {
      const shown = compact(names, width, fixed);
      expect(new Set(shown).size).toBe(names.length);
      expect(compact([...names].reverse(), width, fixed).reverse()).toEqual(shown);
      shown.forEach((label, i) => {
        expect(label.startsWith('0') && label.endsWith('.png')).toBe(true);
        expect(label).toContain(versions[i]);
        if (fixed || label !== names[i]) expect(label.length).toBeLessThanOrEqual(width);
      });
    }
  }
});

it('keeps a distinguishing middle grapheme in fixed rows with a shared beginning and ending', () => {
  const segmenter = new Intl.Segmenter();
  const measure = (text: string) => Array.from(segmenter.segment(text)).length;
  for (const pair of [['102', '103'], ['04-11', '04-12'], ['شَ', 'شُ'], ['e\u0301', 'e\u0300'], ['👩🏾‍🔬', '👨🏾‍🔬']]) {
    for (const separator of [' ', '']) {
      const names = pair.map((word) => ['測'.repeat(30), word, 'ע'.repeat(30)].join(separator));
      const edges = filenameEdges(names);
      for (let width = 6; width <= 32; width++) {
        const labels = names.map((name) => fitFilename(name, edges.get(name)!, width, measure, true)!);
        expect(new Set(labels).size).toBe(pair.length);
        for (const label of labels) {
          expect(label.startsWith('測') && label.endsWith('ע')).toBe(true);
          expect(measure(label)).toBeLessThanOrEqual(width);
        }
      }
    }
  }
});

it('uses a logarithmic number of text measurements even for long unbroken identifiers', () => {
  for (const size of [64, 512, 4096]) {
    const names = ['A', 'B'].map((v) => 'W'.repeat(size) + v + 'W'.repeat(size) + '.svg');
    const edges = filenameEdges(names);
    const shown = names.map((name) => {
      let reads = 0;
      const label = fitFilename(name, edges.get(name)!, 19, (text) => {
        reads++;
        return text.length;
      }, true);
      expect(reads).toBeLessThanOrEqual(12 * Math.ceil(Math.log2(name.length)));
      return label;
    });
    expect(shown[0]).not.toBe(shown[1]);
  }
});
