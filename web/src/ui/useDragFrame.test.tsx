// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import { DRAG_HIT_TARGET_PX, useDragFrame, type UseDragFrameOptions } from './useDragFrame';

function mountHarness(options: UseDragFrameOptions) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);

  function Harness({ opts }: { opts: UseDragFrameOptions }) {
    const { dragging, dragProps } = useDragFrame(opts);
    return (
      <div
        role="slider"
        tabIndex={0}
        data-testid="handle"
        data-state-dragging={dragging ? 'true' : 'false'}
        {...dragProps}
      />
    );
  }

  act(() => {
    root.render(<Harness opts={options} />);
  });

  const el = container.querySelector<HTMLElement>('[data-testid="handle"]')!;
  return {
    el,
    rerender: (next: UseDragFrameOptions) => {
      act(() => {
        root.render(<Harness opts={next} />);
      });
    },
    unmount: () => {
      act(() => root.unmount());
      container.remove();
    },
  };
}

describe('useDragFrame', () => {
  it('exposes shared DA-10 hit target constants', () => {
    expect(DRAG_HIT_TARGET_PX).toEqual({ fine: 24, coarse: 36 });
  });

  it('runs a mouse pointer drag lifecycle and commits on release', () => {
    const onDragStart = vi.fn();
    const onDragMove = vi.fn();
    const onDragEnd = vi.fn();
    const h = mountHarness({ axis: 'x', onDragStart, onDragMove, onDragEnd });

    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          pointerId: 1,
          pointerType: 'mouse',
          clientX: 100,
          clientY: 50,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('true');
    expect(h.el.hasAttribute('data-dragging')).toBe(true);
    expect(onDragStart).toHaveBeenCalledWith({
      pointerId: 1,
      pointerType: 'mouse',
      startX: 100,
      startY: 50,
    });

    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointermove', {
          bubbles: true,
          pointerId: 1,
          pointerType: 'mouse',
          clientX: 140,
          clientY: 55,
        }),
      );
    });
    expect(onDragMove).toHaveBeenCalledWith({
      pointerId: 1,
      pointerType: 'mouse',
      clientX: 140,
      clientY: 55,
      dx: 40,
      dy: 5,
    });

    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerup', {
          bubbles: true,
          pointerId: 1,
          pointerType: 'mouse',
          clientX: 140,
          clientY: 55,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragEnd).toHaveBeenCalledTimes(1);
    h.unmount();
  });

  it('honors touch slop and cancels on Escape, pointercancel, or a second finger', () => {
    const onDragStart = vi.fn();
    const onDragCancel = vi.fn();
    const h = mountHarness({ axis: 'xy', touchSlopPx: 4, onDragStart, onDragCancel });

    // Touch below slop does not start dragging (allows 450ms long-press tips).
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 10,
          pointerType: 'touch',
          isPrimary: true,
          clientX: 50,
          clientY: 50,
        }),
      );
      h.el.dispatchEvent(
        new PointerEvent('pointermove', {
          bubbles: true,
          pointerId: 10,
          pointerType: 'touch',
          clientX: 52,
          clientY: 51,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragStart).not.toHaveBeenCalled();

    // Moving past slop activates drag.
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointermove', {
          bubbles: true,
          pointerId: 10,
          pointerType: 'touch',
          clientX: 60,
          clientY: 50,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('true');
    expect(onDragStart).toHaveBeenCalledTimes(1);

    // Second finger cancels drag.
    act(() => {
      window.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 11,
          pointerType: 'touch',
          clientX: 120,
          clientY: 50,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragCancel).toHaveBeenCalledTimes(1);

    // Start mouse drag, cancel with Escape (stopping propagation).
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          pointerId: 2,
          pointerType: 'mouse',
          clientX: 10,
          clientY: 10,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('true');
    const esc = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
    act(() => {
      window.dispatchEvent(esc);
    });
    expect(esc.defaultPrevented).toBe(true);
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragCancel).toHaveBeenCalledTimes(2);

    // Start mouse drag, cancel with pointercancel.
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          pointerId: 3,
          pointerType: 'mouse',
          clientX: 10,
          clientY: 10,
        }),
      );
      h.el.dispatchEvent(
        new PointerEvent('pointercancel', {
          bubbles: true,
          pointerId: 3,
          pointerType: 'mouse',
        }),
      );
    });
    expect(onDragCancel).toHaveBeenCalledTimes(3);
    h.unmount();
  });

  it('maps Arrow, Shift+Arrow, Home/End, +/- resize, and Delete keys', () => {
    const onStep = vi.fn();
    const onResize = vi.fn();
    const onJump = vi.fn();
    const onDelete = vi.fn();
    const h = mountHarness({ axis: 'x', onStep, onResize, onJump, onDelete });

    const send = (key: string, shiftKey = false) => {
      act(() => {
        h.el.dispatchEvent(new KeyboardEvent('keydown', { key, shiftKey, bubbles: true, cancelable: true }));
      });
    };

    send('ArrowRight');
    send('ArrowLeft', true);
    send('ArrowUp'); // ignored in axis='x'
    send('+');
    send('-', true);
    send('Home');
    send('End');
    send('Delete');
    send('Backspace');

    expect(onStep).toHaveBeenNthCalledWith(1, 1, 0, { coarse: false });
    expect(onStep).toHaveBeenNthCalledWith(2, -1, 0, { coarse: true });
    expect(onStep).toHaveBeenCalledTimes(2);
    expect(onResize).toHaveBeenNthCalledWith(1, 1, { coarse: false });
    expect(onResize).toHaveBeenNthCalledWith(2, -1, { coarse: true });
    expect(onJump).toHaveBeenNthCalledWith(1, 'start');
    expect(onJump).toHaveBeenNthCalledWith(2, 'end');
    expect(onDelete).toHaveBeenCalledTimes(2);
    h.unmount();
  });

  it('cancels on lostpointercapture and invokes onDragCancel on unmount while dragging', () => {
    const onDragStart = vi.fn();
    const onDragCancel = vi.fn();
    const h = mountHarness({ axis: 'x', onDragStart, onDragCancel });

    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          pointerId: 5,
          pointerType: 'mouse',
          clientX: 20,
          clientY: 20,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('true');

    // Losing pointer capture ends the session and invokes onDragCancel.
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('lostpointercapture', {
          bubbles: true,
          pointerId: 5,
          pointerType: 'mouse',
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragCancel).toHaveBeenCalledTimes(1);

    // Unmounting mid-drag invokes onDragCancel cleanly.
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          button: 0,
          pointerId: 6,
          pointerType: 'mouse',
          clientX: 30,
          clientY: 30,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('true');
    h.unmount();
    expect(onDragCancel).toHaveBeenCalledTimes(2);
  });

  it('cancels a pending touch session if a second finger lands anywhere during slop', () => {
    const onDragStart = vi.fn();
    const onDragMove = vi.fn();
    const onDragCancel = vi.fn();
    const h = mountHarness({ axis: 'x', touchSlopPx: 8, onDragStart, onDragMove, onDragCancel });

    // First finger touches down (in slop, not started yet).
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 20,
          pointerType: 'touch',
          isPrimary: true,
          clientX: 50,
          clientY: 50,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');

    // Second finger touches down elsewhere on the window before slop completes.
    act(() => {
      window.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 21,
          pointerType: 'touch',
          isPrimary: true,
          clientX: 200,
          clientY: 100,
        }),
      );
    });

    // Moving the first finger past slop must NOT start a drag.
    act(() => {
      h.el.dispatchEvent(
        new PointerEvent('pointermove', {
          bubbles: true,
          pointerId: 20,
          pointerType: 'touch',
          clientX: 100,
          clientY: 50,
        }),
      );
    });
    expect(h.el.dataset.stateDragging).toBe('false');
    expect(onDragStart).not.toHaveBeenCalled();
    expect(onDragMove).not.toHaveBeenCalled();
    expect(onDragCancel).not.toHaveBeenCalled();
    h.unmount();
  });
});
