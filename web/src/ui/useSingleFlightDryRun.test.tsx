// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import { useSingleFlightDryRun, type SingleFlightDryRunState } from './useSingleFlightDryRun';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe('useSingleFlightDryRun', () => {
  it('coalesces concurrent calls so at most one is in flight and latest wins', async () => {
    const calls: string[] = [];
    const resolvers = new Map<string, ReturnType<typeof deferred<{ label: string; state_version: number }>>>();

    const execute = vi.fn((arg: string) => {
      calls.push(arg);
      const d = deferred<{ label: string; state_version: number }>();
      resolvers.set(arg, d);
      return d.promise;
    });

    let latest!: SingleFlightDryRunState<string, { label: string; state_version: number }>;
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    function Harness({ gen }: { gen: number }) {
      latest = useSingleFlightDryRun({ execute, generation: gen });
      return null;
    }

    act(() => root.render(<Harness gen={1} />));

    // Fire 3 rapid calls: only 'a' runs immediately; 'b' is superseded by 'c'.
    act(() => {
      latest.run('a');
      latest.run('b');
      latest.run('c');
    });
    expect(calls).toEqual(['a']);
    expect(latest.pending).toBe(true);

    // Resolving stale 'a' must NOT publish 'a' because 'c' superseded it, and immediately starts 'c'.
    await act(async () => {
      resolvers.get('a')!.resolve({ label: 'a', state_version: 1 });
      await Promise.resolve();
    });
    expect(latest.data).toBeNull();
    expect(calls).toEqual(['a', 'c']);
    expect(latest.pending).toBe(true);

    // Resolving 'c' publishes data and stateVersion and clears pending.
    await act(async () => {
      resolvers.get('c')!.resolve({ label: 'c', state_version: 7 });
      await Promise.resolve();
    });
    expect(latest.data).toEqual({ label: 'c', state_version: 7 });
    expect(latest.stateVersion).toBe(7);
    expect(latest.pending).toBe(false);

    // Changing generation resets state and drops in-flight replies.
    act(() => {
      latest.run('d');
    });
    expect(latest.pending).toBe(true);
    act(() => root.render(<Harness gen={2} />));
    expect(latest.data).toBeNull();
    expect(latest.stateVersion).toBeNull();
    expect(latest.pending).toBe(false);

    await act(async () => {
      resolvers.get('d')!.resolve({ label: 'd', state_version: 99 });
      await Promise.resolve();
    });
    expect(latest.data).toBeNull();

    act(() => root.unmount());
    container.remove();
  });

  it('captures errors cleanly and recovers on subsequent success', async () => {
    const onError = vi.fn();
    let shouldFail = true;
    const execute = vi.fn(async (n: number) => {
      if (shouldFail) throw new Error(`boom-${n}`);
      return { ok: n, state_version: n };
    });

    let latest!: SingleFlightDryRunState<number, { ok: number; state_version: number }>;
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    function Harness() {
      latest = useSingleFlightDryRun({ execute, onError });
      return null;
    }

    act(() => root.render(<Harness />));
    await act(async () => {
      latest.run(1);
      await Promise.resolve();
    });
    expect(onError).toHaveBeenCalledTimes(1);
    expect((latest.error as Error).message).toBe('boom-1');
    expect(latest.pending).toBe(false);

    shouldFail = false;
    await act(async () => {
      latest.run(2);
      await Promise.resolve();
    });
    expect(latest.error).toBeNull();
    expect(latest.data).toEqual({ ok: 2, state_version: 2 });
    expect(latest.stateVersion).toBe(2);

    act(() => root.unmount());
    container.remove();
  });

  it('pumps a queued request in a new generation when an older-generation request settles', async () => {
    const calls: string[] = [];
    const resolvers = new Map<string, ReturnType<typeof deferred<{ label: string; state_version: number }>>>();

    const execute = vi.fn((arg: string) => {
      calls.push(arg);
      const d = deferred<{ label: string; state_version: number }>();
      resolvers.set(arg, d);
      return d.promise;
    });

    let latest!: SingleFlightDryRunState<string, { label: string; state_version: number }>;
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    function Harness({ gen }: { gen: number }) {
      latest = useSingleFlightDryRun({ execute, generation: gen });
      return null;
    }

    act(() => root.render(<Harness gen={1} />));

    // Start a request in gen 1.
    act(() => {
      latest.run('old');
    });
    expect(calls).toEqual(['old']);
    expect(latest.pending).toBe(true);

    // Switch to gen 2 while 'old' is still in flight, then queue 'new' in gen 2.
    act(() => root.render(<Harness gen={2} />));
    act(() => {
      latest.run('new');
    });
    expect(calls).toEqual(['old']);
    expect(latest.pending).toBe(true);

    // When 'old' settles, its stale reply is dropped and 'new' starts cleanly.
    await act(async () => {
      resolvers.get('old')!.resolve({ label: 'old', state_version: 1 });
      await Promise.resolve();
    });
    expect(latest.data).toBeNull();
    expect(calls).toEqual(['old', 'new']);
    expect(latest.pending).toBe(true);

    // When 'new' settles, it publishes and clears pending.
    await act(async () => {
      resolvers.get('new')!.resolve({ label: 'new', state_version: 2 });
      await Promise.resolve();
    });
    expect(latest.data).toEqual({ label: 'new', state_version: 2 });
    expect(latest.stateVersion).toBe(2);
    expect(latest.pending).toBe(false);

    act(() => root.unmount());
    container.remove();
  });
});
