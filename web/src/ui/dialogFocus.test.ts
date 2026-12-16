// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it } from 'vitest';
import { useDialogOpener } from './dialogFocus';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('dialog opener lifetime', () => {
  afterEach(() => {
    document.body.replaceChildren();
  });

  function mount() {
    const host = document.createElement('div');
    const other = document.createElement('button');
    document.body.append(host, other);
    const root = createRoot(host);
    let opener!: () => HTMLElement | null;
    function Layer({ alive }: { alive: boolean }) {
      const { openerRef, onFocusCapture } = useDialogOpener(alive, host);
      opener = () => openerRef.current;
      return alive && createElement('section', { 'data-q-slot': 'dialog', onFocusCapture },
        createElement('input'), createElement('div', { 'data-q-slot': 'lightbox' }, createElement('button')),
      );
    }
    const show = (alive: boolean) => act(() => root.render(createElement(Layer, { alive })));
    show(true);
    const enter = (relatedTarget: EventTarget | null, tag = 'input') =>
      host.querySelector(tag)!.dispatchEvent(new FocusEvent('focusin', { bubbles: true, relatedTarget }));
    return { enter, other, show, opener: () => opener(), unmount: () => act(() => root.unmount()) };
  }

  it('takes a restored opener only on the first entry of its own layer, and resets on reopen', () => {
    const first = document.createElement('button');
    document.body.append(first);
    const layer = mount();
    layer.enter(layer.other, 'button');
    layer.enter(first);
    layer.enter(layer.other);
    expect(layer.opener()).toBe(first);
    layer.show(false);
    layer.other.focus();
    layer.show(true);
    layer.enter(first);
    expect(layer.opener()).toBe(layer.other);
    layer.unmount();
  });

  it.each(['removed', 'disabled', 'inert', 'internal', 'none'])('rejects a %s source without adopting later focus', (kind) => {
    const layer = mount();
    const source = layer.other;
    if (kind === 'removed') source.remove();
    if (kind === 'disabled') source.disabled = true;
    if (kind === 'inert') source.setAttribute('inert', '');
    layer.enter(kind === 'none' ? null : kind === 'internal' ? document.querySelector('input') : source);
    const later = document.createElement('button');
    document.body.append(later);
    layer.enter(later);
    expect(layer.opener()).toBeNull();
    layer.unmount();
  });
});
