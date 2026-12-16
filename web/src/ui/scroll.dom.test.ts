// @vitest-environment happy-dom
import { afterEach, expect, it } from 'vitest';
import { scrollElementIntoContainer } from './scroll';

afterEach(() => document.body.replaceChildren());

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
