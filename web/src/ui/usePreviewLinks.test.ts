import { describe, expect, it } from 'vitest';
import { findPreviewLink, previewLinkAttrs } from './usePreviewLinks';

const LINKS = ['format', 'registration', 'flip'] as const;

function fakeElement(link: string | null, parent: Element | null = null): Element {
  const el = {
    getAttribute: (name: string) => (name === 'data-link' ? link : null),
    closest(selector: string): Element | null {
      if (selector !== '[data-link]') return null;
      if (link !== null) return this as unknown as Element;
      return parent ? parent.closest(selector) : null;
    },
  };
  return el as unknown as Element;
}

describe('usePreviewLinks helpers', () => {
  it('builds data-link attributes with optional click target marker', () => {
    expect(previewLinkAttrs('format')).toEqual({
      'data-link': 'format',
      'data-link-target': undefined,
    });
    expect(previewLinkAttrs('flip', true)).toEqual({
      'data-link': 'flip',
      'data-link-target': '',
    });
  });

  it('resolves valid ancestor links and ignores unknown or non-element targets', () => {
    const origElement = globalThis.Element;
    class StubElement {}
    globalThis.Element = StubElement as unknown as typeof Element;
    try {
      const parent = Object.assign(new StubElement(), fakeElement('registration'));
      const child = Object.assign(new StubElement(), fakeElement(null, parent as unknown as Element));
      const unknown = Object.assign(new StubElement(), fakeElement('bogus'));

      expect(findPreviewLink(child as unknown as EventTarget, LINKS)).toBe('registration');
      expect(findPreviewLink(unknown as unknown as EventTarget, LINKS)).toBeNull();
      expect(findPreviewLink(null, LINKS)).toBeNull();
    } finally {
      globalThis.Element = origElement;
    }
  });
});
