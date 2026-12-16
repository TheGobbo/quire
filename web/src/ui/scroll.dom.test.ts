// @vitest-environment happy-dom
import { afterEach, expect, it } from 'vitest';
import { isInScrollport, scrollElementIntoContainer } from './scroll';

afterEach(() => document.body.replaceChildren());

it('counts an element in its scrollport only while every edge shows inside each clipping ancestor', () => {
  const dock = document.body.appendChild(document.createElement('aside'));
  dock.style.overflowY = 'hidden';
  dock.getBoundingClientRect = () => new DOMRect(0, 80, 300, 400);
  const stage = dock.appendChild(document.createElement('div'));
  stage.style.overflowY = 'auto';
  stage.getBoundingClientRect = () => new DOMRect(0, 100, 300, 500);
  const row = stage.appendChild(document.createElement('div'));
  for (const [top, height, inside] of [
    [100, 40, true], [440, 40, true], [460, 40, false], [90, 40, false], [700, 40, false], [200, 300, false],
  ] as const) {
    row.getBoundingClientRect = () => new DOMRect(20, top, 100, height);
    expect(isInScrollport(row), `${top}+${height}`).toBe(inside);
  }
});

it('reveals a link below its own section heading without moving the outer panel', () => {
  const panel = document.body.appendChild(document.createElement('aside'));
  panel.style.overflow = 'hidden';
  const stage = panel.appendChild(document.createElement('div'));
  const head = stage.appendChild(document.createElement('button'));
  const link = stage.appendChild(document.createElement('a'));
  Object.defineProperties(stage, { clientHeight: { value: 200 }, scrollHeight: { value: 1000 } });
  stage.getBoundingClientRect = () => new DOMRect(0, 50, 200, 200);
  stage.scrollTo = (options) => { stage.scrollTop = (options as ScrollToOptions).top!; };
  link.getBoundingClientRect = () => new DOMRect(0, 450 - stage.scrollTop, 100, 24);

  for (const height of [32, 44]) {
    head.style.position = 'sticky';
    head.getBoundingClientRect = () => new DOMRect(0, 50, 200, height);
    for (const from of [0, 375, 750]) {
      stage.scrollTop = from;
      scrollElementIntoContainer(link, { container: stage, stickyHeader: head });
      expect(link.getBoundingClientRect().top).toBeGreaterThanOrEqual(head.getBoundingClientRect().bottom);
      expect(link.getBoundingClientRect().bottom).toBeLessThanOrEqual(stage.getBoundingClientRect().bottom);
      expect(panel.scrollTop).toBe(0);
    }
  }
});

it('centers a fitting target in the visible space only when padding would clip it', () => {
  const outer = document.createElement('div');
  const stage = document.createElement('div');
  const sticky = document.createElement('header');
  const target = document.createElement('div');
  outer.style.overflowY = 'hidden';
  stage.style.scrollPaddingTop = '24px';
  sticky.style.position = 'sticky';
  sticky.dataset.stickyHeader = '';
  document.body.append(outer);
  outer.append(stage);
  stage.append(sticky, target);
  Object.defineProperties(stage, { clientHeight: { value: 100 }, scrollHeight: { value: 1000 } });
  stage.getBoundingClientRect = () => new DOMRect(0, 0, 100, 100);
  stage.scrollTo = (options) => { stage.scrollTop = (options as ScrollToOptions).top!; };

  for (const [top, bottom, pinned] of [[0, 100, 0], [0, 70, 0], [0, 54, 0], [56, 100, 0], [0, 58, 24]]) {
    outer.getBoundingClientRect = () => new DOMRect(0, top, 100, bottom - top);
    sticky.getBoundingClientRect = () => new DOMRect(0, 0, 100, pinned);
    for (const height of [16, 22.5, 112]) {
      target.getBoundingClientRect = () => new DOMRect(0, 400 - stage.scrollTop, 80, height);
      const scroll = (block: 'start' | 'center' | 'nearest') => {
        scrollElementIntoContainer(target, { container: stage, block });
        return target.getBoundingClientRect().top;
      };
      stage.scrollTop = 0;
      const start = scroll('start');
      expect(start).toBe(pinned ? 36 : 24);
      const result = scroll('center');
      expect(scroll('center')).toBe(result);
      if (height > bottom - Math.max(top, pinned)) {
        expect(result).toBe(start);
        const fragment = new DOMRect(0, result + 28, 80, 16);
        scrollElementIntoContainer(target, { container: stage, block: 'center', fallbackRect: fragment });
        const line = target.getBoundingClientRect().top + 28;
        expect(line).toBeGreaterThanOrEqual(Math.max(top, pinned));
        expect(line + fragment.height).toBeLessThanOrEqual(bottom);
      } else {
        expect(result).toBeGreaterThanOrEqual(Math.max(top, pinned));
        expect(result + height).toBeLessThanOrEqual(bottom);
        if (top === 0 && bottom >= 70 && height === 16) expect(result).toBe(48);
      }
      stage.scrollTop = 500;
      expect(scroll('nearest')).toBe(start);
    }
  }
});

it('centers a fitting group above the scroll cue and keeps the first row visible when the group is too tall', () => {
  const stage = document.createElement('div');
  const first = document.createElement('div');
  const last = document.createElement('div');
  document.body.append(stage);
  stage.append(first, last);
  stage.style.scrollPaddingTop = '40px';
  stage.style.scrollPaddingBottom = '44px';
  Object.defineProperties(stage, { clientHeight: { value: 300 }, scrollHeight: { value: 1500 } });
  stage.getBoundingClientRect = () => new DOMRect(0, 0, 300, 300);
  stage.scrollTo = (options) => { stage.scrollTop = (options as ScrollToOptions).top!; };
  for (const rowHeight of [48, 68, 92]) {
    first.getBoundingClientRect = () => new DOMRect(0, 500 - stage.scrollTop, 270, rowHeight);
    for (const gap of [6, 32, 600]) {
      last.getBoundingClientRect = () => new DOMRect(0, first.getBoundingClientRect().bottom + gap, 270, rowHeight);
      for (const from of [0, 900]) {
        stage.scrollTop = from;
        scrollElementIntoContainer(first, { block: 'center', container: stage, centerThrough: last });
        const start = first.getBoundingClientRect().top;
        const end = (2 * rowHeight + gap <= 300 - 40 - 44 ? last : first).getBoundingClientRect().bottom;
        expect(start).toBeGreaterThanOrEqual(40);
        expect(end).toBeLessThanOrEqual(300 - 44);
        expect(start - 40).toBe(300 - 44 - end);
      }
    }
  }
});
