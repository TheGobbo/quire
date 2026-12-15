// @vitest-environment happy-dom
import { act, Component, lazy, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { LazyDialogSlot, LazySlot } from './LazySlot';

class ParentBoundary extends Component<
  { children: ReactNode; onParentError: (error: Error) => void },
  { caught: boolean }
> {
  override state = { caught: false };

  static getDerivedStateFromError() {
    return { caught: true };
  }

  override componentDidCatch(error: Error) {
    this.props.onParentError(error);
  }

  override render() {
    return this.state.caught ? <div data-testid="parent-crashed">crashed</div> : this.props.children;
  }
}

describe('LazySlot', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('catches a failed lazy chunk locally without propagating to a parent boundary, notifies onError, and recovers when resetKey changes', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const onParentError = vi.fn();
    const onError = vi.fn();

    const chunkError = new Error('Failed to fetch dynamically imported module');
    let rejectChunk!: (err: Error) => void;
    const BrokenChunk = lazy(
      () =>
        new Promise<{ default: () => ReactNode }>((_resolve, reject) => {
          rejectChunk = reject;
        }),
    );

    const HealthyChunk = () => <div data-testid="recovered-content">Recovered</div>;

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    function Harness({ resetKey, broken }: { resetKey: string; broken: boolean }) {
      return (
        <ParentBoundary onParentError={onParentError}>
          <div data-testid="sibling-content">Open book stays intact</div>
          <LazySlot
            resetKey={resetKey}
            fallback={<div data-testid="slot-loading">Loading chunk</div>}
            onError={onError}
          >
            {broken ? <BrokenChunk /> : <HealthyChunk />}
          </LazySlot>
        </ParentBoundary>
      );
    }

    // Initially renders the Suspense fallback while the lazy chunk is pending.
    act(() => root.render(<Harness resetKey="attempt-1" broken />));
    expect(container.querySelector('[data-testid="slot-loading"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="sibling-content"]')).not.toBeNull();

    // Rejecting the chunk catches locally, renders null, calls onError, and keeps siblings intact.
    await act(async () => {
      rejectChunk(chunkError);
      await Promise.resolve();
    });

    expect(onParentError).not.toHaveBeenCalled();
    expect(onError).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith(chunkError);
    expect(container.querySelector('[data-testid="parent-crashed"]')).toBeNull();
    expect(container.querySelector('[data-testid="slot-loading"]')).toBeNull();
    expect(container.querySelector('[data-testid="sibling-content"]')).not.toBeNull();

    // Changing resetKey clears the error state so a subsequent retry mounts cleanly.
    act(() => root.render(<Harness resetKey="attempt-2" broken={false} />));
    expect(container.querySelector('[data-testid="recovered-content"]')?.textContent).toBe('Recovered');
    expect(onParentError).not.toHaveBeenCalled();

    act(() => root.unmount());
    container.remove();
  });

  it.each(['active', 'dismissed'])('a failed modal import respects the %s request', async (owner) => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const onClose = vi.fn();
    const onError = vi.fn();
    const failure = new Error('Chunk request failed');
    let reject!: (error: unknown) => void;
    const Child = lazy(() => new Promise<{ default: () => ReactNode }>((_, fail) => { reject = fail; }));
    const host = document.createElement('div');
    document.body.append(host);
    const root = createRoot(host);
    try {
      act(() => root.render(
        <LazyDialogSlot title="Options" onClose={onClose} onError={onError}>
          <Child />
        </LazyDialogSlot>,
      ));
      const modal = document.querySelector('[role="dialog"]');
      expect(modal?.textContent).toContain('Options');
      expect(modal?.textContent).toContain('Loading…');
      expect(modal?.querySelector('button')).toBeNull();
      expect(modal?.querySelector('[role="status"]')).toBeNull();

      if (owner === 'dismissed') act(() => root.render(<button>Next action</button>));
      await act(async () => { reject(failure); });
      expect(document.querySelector('[role="dialog"]')).toBeNull();
      if (owner === 'active') {
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(onError).toHaveBeenCalledExactlyOnceWith(failure);
      } else {
        expect(onClose).not.toHaveBeenCalled();
        expect(onError).not.toHaveBeenCalled();
      }
    } finally {
      act(() => root.unmount());
      host.remove();
    }
  });

  it('renders an optional errorFallback when a child throws and clears it when resetKey changes', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const onError = vi.fn();

    function ExplodingChild({ shouldThrow }: { shouldThrow: boolean }) {
      if (shouldThrow) throw new Error('chunk render failure');
      return <div data-testid="ok-child">Healthy</div>;
    }

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    act(() =>
      root.render(
        <LazySlot
          resetKey={1}
          errorFallback={<div data-testid="slot-error-fallback">Unavailable</div>}
          onError={onError}
        >
          <ExplodingChild shouldThrow />
        </LazySlot>,
      ),
    );

    expect(onError).toHaveBeenCalledTimes(1);
    expect(container.querySelector('[data-testid="slot-error-fallback"]')?.textContent).toBe('Unavailable');

    act(() =>
      root.render(
        <LazySlot
          resetKey={2}
          errorFallback={<div data-testid="slot-error-fallback">Unavailable</div>}
          onError={onError}
        >
          <ExplodingChild shouldThrow={false} />
        </LazySlot>,
      ),
    );

    expect(container.querySelector('[data-testid="slot-error-fallback"]')).toBeNull();
    expect(container.querySelector('[data-testid="ok-child"]')?.textContent).toBe('Healthy');

    act(() => root.unmount());
    container.remove();
  });
});
