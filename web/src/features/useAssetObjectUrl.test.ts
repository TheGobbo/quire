import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AssetBinary } from '@/client/types';
import {
  type AssetBytesFetcher,
  createAssetObjectUrlController,
  type LoadedAssetUrl,
  REVOKE_DELAY_MS,
  scheduleRevokeObjectUrl,
} from './useAssetObjectUrl';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (err: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeBinary(tag: number): AssetBinary {
  return { mime: 'image/png', bytes: new Uint8Array([tag]) };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

describe('useAssetObjectUrl lifecycle', () => {
  let createdUrls: string[];
  let revokedUrls: string[];
  let nextUrlId: number;
  let createSpy: ReturnType<typeof vi.spyOn>;
  let revokeSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    vi.useFakeTimers();
    createdUrls = [];
    revokedUrls = [];
    nextUrlId = 0;
    createSpy = vi.spyOn(URL, 'createObjectURL').mockImplementation(() => {
      nextUrlId += 1;
      const url = `blob:test-asset-${nextUrlId}`;
      createdUrls.push(url);
      return url;
    });
    revokeSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation((url: string) => {
      revokedUrls.push(url);
    });
  });

  afterEach(() => {
    vi.runAllTimers();
    vi.useRealTimers();
    createSpy.mockRestore();
    revokeSpy.mockRestore();
  });

  it('defers revocation on rapid unmount instead of revoking synchronously on tick 0', async () => {
    const fetch1 = deferred<AssetBinary>();
    const client: AssetBytesFetcher = {
      getAssetPreview: vi.fn(() => fetch1.promise),
    };
    let latest: LoadedAssetUrl | null | undefined;
    const ctrl = createAssetObjectUrlController((entry) => {
      latest = entry;
    });

    ctrl.sync(client, 'init-a', 'initials', 0);
    fetch1.resolve(makeBinary(1));
    await flushMicrotasks();

    expect(createdUrls).toEqual(['blob:test-asset-1']);
    expect(latest).toEqual({
      assetId: 'init-a',
      category: 'initials',
      url: 'blob:test-asset-1',
      mime: 'image/png',
      revision: 0,
    });

    ctrl.dispose();

    // Never revoked synchronously on tick 0 or before REVOKE_DELAY_MS elapses.
    expect(revokedUrls).toEqual([]);
    vi.advanceTimersByTime(REVOKE_DELAY_MS - 1);
    expect(revokedUrls).toEqual([]);

    vi.advanceTimersByTime(1);
    expect(revokedUrls).toEqual(['blob:test-asset-1']);
  });

  it('keeps the previous valid URL displayed across a rev bump, then revokes it after REVOKE_DELAY_MS', async () => {
    const fetch1 = deferred<AssetBinary>();
    const fetch2 = deferred<AssetBinary>();
    const getAssetPreview = vi
      .fn<AssetBytesFetcher['getAssetPreview']>()
      .mockReturnValueOnce(fetch1.promise)
      .mockReturnValueOnce(fetch2.promise);
    const client: AssetBytesFetcher = { getAssetPreview };

    let latest: LoadedAssetUrl | null | undefined;
    const ctrl = createAssetObjectUrlController((entry) => {
      latest = entry;
    });

    ctrl.sync(client, 'init-a', 'initials', 0);
    fetch1.resolve(makeBinary(1));
    await flushMicrotasks();

    expect(ctrl.getUrl('init-a', 'initials')).toBe('blob:test-asset-1');

    // Bumping `rev` keeps `blob:test-asset-1` live and displayed while the refresh loads.
    ctrl.sync(client, 'init-a', 'initials', 1);
    expect(ctrl.getUrl('init-a', 'initials')).toBe('blob:test-asset-1');
    expect(latest).toEqual({
      assetId: 'init-a',
      category: 'initials',
      url: 'blob:test-asset-1',
      mime: 'image/png',
      revision: 0,
    });
    expect(revokedUrls).toEqual([]);

    // Once the refreshed bytes resolve, the new URL replaces it and the old URL is revoked later.
    fetch2.resolve({ ...makeBinary(2), mime: 'image/svg+xml' });
    await flushMicrotasks();

    expect(ctrl.getUrl('init-a', 'initials')).toBe('blob:test-asset-2');
    expect(latest).toEqual({
      assetId: 'init-a',
      category: 'initials',
      url: 'blob:test-asset-2',
      mime: 'image/svg+xml',
      revision: 1,
    });
    expect(revokedUrls).toEqual([]);

    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(revokedUrls).toEqual(['blob:test-asset-1']);

    ctrl.dispose();
    expect(revokedUrls).toEqual(['blob:test-asset-1']);
    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(revokedUrls).toEqual(['blob:test-asset-1', 'blob:test-asset-2']);
  });

  it.each(['blocked', 'failed'])('settles a %s initial preview and ignores a late failure after switching', async (outcome) => {
    const first = deferred<AssetBinary | null>();
    const next = deferred<AssetBinary>();
    const getAssetPreview = vi.fn<AssetBytesFetcher['getAssetPreview']>()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(next.promise)
      .mockResolvedValueOnce(makeBinary(3));
    const onChange = vi.fn();
    const ctrl = createAssetObjectUrlController(onChange);
    ctrl.sync({ getAssetPreview }, 'a', 'pages', 0);
    expect(onChange).toHaveBeenLastCalledWith(undefined);
    if (outcome === 'blocked') first.resolve(null);
    else first.reject(new Error('Unavailable'));
    await flushMicrotasks();
    expect(onChange).toHaveBeenLastCalledWith(null);
    ctrl.sync({ getAssetPreview }, 'b', 'pages', 0);
    expect(onChange).toHaveBeenLastCalledWith(undefined);
    ctrl.sync({ getAssetPreview }, 'c', 'pages', 0);
    await flushMicrotasks();
    next.reject(new Error('Unavailable'));
    await flushMicrotasks();
    expect(onChange).toHaveBeenLastCalledWith(expect.objectContaining({ assetId: 'c' }));
    ctrl.dispose();
  });

  it('clears a superseded thumbnail without creating a URL for a blocked preview', async () => {
    const getAssetPreview = vi
      .fn<AssetBytesFetcher['getAssetPreview']>()
      .mockResolvedValueOnce(makeBinary(1))
      .mockResolvedValue(null);
    const onChange = vi.fn();
    const ctrl = createAssetObjectUrlController(onChange);
    ctrl.sync({ getAssetPreview }, 'plate', 'pages', 0);
    await flushMicrotasks();
    ctrl.sync({ getAssetPreview }, 'plate', 'pages', 1);
    await flushMicrotasks();
    expect(getAssetPreview).toHaveBeenLastCalledWith('plate', 'pages', expect.any(AbortSignal));
    expect(createdUrls).toEqual(['blob:test-asset-1']);
    expect(ctrl.getUrl('plate', 'pages')).toBeNull();
    expect(onChange).toHaveBeenLastCalledWith(null);
    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(revokedUrls).toEqual(createdUrls);
  });

  it('immediately hides the old URL and schedules deferred revocation when assetId changes or clears', async () => {
    const fetchA = deferred<AssetBinary>();
    const fetchB = deferred<AssetBinary>();
    const getAssetPreview = vi
      .fn<AssetBytesFetcher['getAssetPreview']>()
      .mockReturnValueOnce(fetchA.promise)
      .mockReturnValueOnce(fetchB.promise);
    const client: AssetBytesFetcher = { getAssetPreview };

    const seen: Array<LoadedAssetUrl | null | undefined> = [];
    const ctrl = createAssetObjectUrlController((entry) => {
      seen.push(entry);
    });

    ctrl.sync(client, 'img-a', undefined, 0);
    expect(getAssetPreview).toHaveBeenCalledWith('img-a', undefined, expect.any(AbortSignal));
    fetchA.resolve(makeBinary(1));
    await flushMicrotasks();
    expect(ctrl.getUrl('img-a', undefined)).toBe('blob:test-asset-1');

    // Switching assetId immediately hides img-a's URL without synchronously revoking it.
    ctrl.sync(client, 'img-b', undefined, 0);
    expect(ctrl.getUrl('img-b', undefined)).toBeNull();
    expect(ctrl.getUrl('img-a', undefined)).toBeNull();
    expect(seen.at(-1)).toBeUndefined();
    expect(revokedUrls).toEqual([]);

    fetchB.resolve(makeBinary(2));
    await flushMicrotasks();
    expect(ctrl.getUrl('img-b', undefined)).toBe('blob:test-asset-2');

    // Clearing to null hides img-b immediately and schedules its deferred revocation too.
    ctrl.sync(client, null, undefined, 0);
    expect(ctrl.getUrl('img-b', undefined)).toBeNull();
    expect(seen.at(-1)).toBeNull();
    expect(revokedUrls).toEqual([]);

    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(revokedUrls).toEqual(['blob:test-asset-1', 'blob:test-asset-2']);
  });

  it('creates zero object URLs when an in-flight getAssetPreview is cancelled by unmount or newer sync', async () => {
    const staleFetch = deferred<AssetBinary>();
    const freshFetch = deferred<AssetBinary>();
    const unmountedFetch = deferred<AssetBinary>();
    const getAssetPreview = vi
      .fn<AssetBytesFetcher['getAssetPreview']>()
      .mockReturnValueOnce(staleFetch.promise)
      .mockReturnValueOnce(freshFetch.promise)
      .mockReturnValueOnce(unmountedFetch.promise);
    const client: AssetBytesFetcher = { getAssetPreview };

    const ctrl = createAssetObjectUrlController(() => {});

    ctrl.sync(client, 'orn-1', 'ornaments', 0);
    ctrl.sync(client, 'orn-1', 'ornaments', 1);

    expect(getAssetPreview.mock.calls[0][2]?.aborted).toBe(true);
    expect(getAssetPreview.mock.calls[1][2]?.aborted).toBe(false);

    // Resolving the superseded request must not allocate an object URL.
    staleFetch.resolve(makeBinary(1));
    await flushMicrotasks();
    expect(createdUrls).toEqual([]);

    // Resolving the active request creates one object URL.
    freshFetch.resolve(makeBinary(2));
    await flushMicrotasks();
    expect(createdUrls).toEqual(['blob:test-asset-1']);

    // Starting another request and unmounting before it resolves must not create any URL.
    ctrl.sync(client, 'orn-2', 'ornaments', 0);
    ctrl.dispose();
    expect(getAssetPreview.mock.calls[2][2]?.aborted).toBe(true);
    unmountedFetch.resolve(makeBinary(3));
    await flushMicrotasks();

    expect(createdUrls).toEqual(['blob:test-asset-1']);
    expect(revokedUrls).toEqual([]);

    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(revokedUrls).toEqual(['blob:test-asset-1']);
  });

  it('revokes every created object URL exactly once and deduplicates repeated schedules', async () => {
    const fetch1 = deferred<AssetBinary>();
    const fetch2 = deferred<AssetBinary>();
    const fetch3 = deferred<AssetBinary>();
    const getAssetPreview = vi
      .fn<AssetBytesFetcher['getAssetPreview']>()
      .mockReturnValueOnce(fetch1.promise)
      .mockReturnValueOnce(fetch2.promise)
      .mockReturnValueOnce(fetch3.promise);
    const client: AssetBytesFetcher = { getAssetPreview };

    const ctrl = createAssetObjectUrlController(() => {});
    ctrl.sync(client, 'page-1', 'pages', 0);
    fetch1.resolve(makeBinary(1));
    await flushMicrotasks();

    ctrl.sync(client, 'page-1', 'pages', 1);
    fetch2.resolve(makeBinary(2));
    await flushMicrotasks();

    ctrl.sync(client, 'page-2', 'pages', 0);
    fetch3.resolve(makeBinary(3));
    await flushMicrotasks();

    // Redundant explicit schedule calls on an already-queued URL must still revoke only once.
    scheduleRevokeObjectUrl('blob:test-asset-1');
    scheduleRevokeObjectUrl('blob:test-asset-1');

    ctrl.dispose();
    ctrl.dispose();

    vi.advanceTimersByTime(REVOKE_DELAY_MS);
    expect(createdUrls).toEqual(['blob:test-asset-1', 'blob:test-asset-2', 'blob:test-asset-3']);
    expect(revokedUrls).toEqual(['blob:test-asset-1', 'blob:test-asset-2', 'blob:test-asset-3']);
    expect(new Set(revokedUrls).size).toBe(createdUrls.length);
  });
});
