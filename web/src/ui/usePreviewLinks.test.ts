import { describe, expect, it } from 'vitest';
import {
  findPreviewLink,
  linkedPreviewLink,
  previewLinkAttrs,
  type PreviewFocusInput,
  type PreviewLinkEvent,
  type PreviewLinkState,
  previewLinkReducer,
} from './usePreviewLinks';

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

type Link = (typeof LINKS)[number];

function run(events: PreviewLinkEvent<Link>[]): PreviewLinkState<Link> {
  return events.reduce(previewLinkReducer<Link>, { hoverLink: null, focusLink: null });
}

describe('preview link state', () => {
  const pointerLeaves: PreviewLinkEvent<Link> = { type: 'hover', link: null };
  const focusBy = (input: PreviewFocusInput, link: Link | null = 'flip'): PreviewLinkEvent<Link> => ({
    type: 'focus',
    link,
    input,
  });

  it('a mouse-clicked control stops linking its figure once the pointer leaves', () => {
    for (const link of LINKS) {
      const state = run([{ type: 'hover', link }, focusBy('mouse', link), pointerLeaves]);
      expect(linkedPreviewLink(state)).toBeNull();
    }
  });

  it('keyboard or touch focus keeps the figure linked after the pointer leaves, until blur', () => {
    const focused = run([{ type: 'hover', link: 'format' }, focusBy('other'), pointerLeaves]);
    expect(linkedPreviewLink(focused)).toBe('flip');
    expect(linkedPreviewLink(previewLinkReducer(focused, { type: 'blur' }))).toBeNull();
  });

  it('clicking a figure part keeps its control linked even though the click focused it by mouse', () => {
    const state = run([
      { type: 'hover', link: 'registration' },
      focusBy('mouse', 'registration'),
      { type: 'activate', link: 'registration' },
      pointerLeaves,
    ]);
    expect(linkedPreviewLink(state)).toBe('registration');
  });

  it('a mouse click on another control drops the link a keyboard focus left behind', () => {
    const state = run([focusBy('other', 'format'), { type: 'blur' }, focusBy('mouse', 'flip')]);
    expect(linkedPreviewLink(state)).toBeNull();
  });

  it('hover wins over focus while the pointer is on a part', () => {
    const state = run([focusBy('other', 'format'), { type: 'hover', link: 'flip' }]);
    expect(linkedPreviewLink(state)).toBe('flip');
  });
});
