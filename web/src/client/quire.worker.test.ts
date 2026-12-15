import { readFileSync } from 'node:fs';
import { afterEach, expect, it, vi } from 'vitest';
import { buildMonochromePng, buildSampleFontZip, buildSamplePng } from '../../e2e/fixtures';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.resetModules();
});

async function startWorker() {
  const worker = { postMessage: vi.fn(), onmessage: async (_event: unknown) => {} };
  vi.stubGlobal('self', worker);
  vi.stubGlobal('fetch', async (url: string | URL) =>
    typeof url === 'string'
      ? new Response(null, { status: 404 })
      : new Response(readFileSync('src/wasm-pkg/quire_wasm_bg.wasm'), {
          headers: { 'Content-Type': 'application/wasm' },
        }),
  );
  await import('./quire.worker');
  const call = async (method: string, ...args: unknown[]) => {
    await worker.onmessage({ data: { id: 1, method, args } });
    const reply = worker.postMessage.mock.lastCall?.[0];
    if (!reply?.ok) throw Object.assign(new Error(reply?.error), reply);
    return reply.result;
  };

  await call('init');
  return call;
}

it('keeps oversized browser originals recoverable and reserves their names without replaying them', async () => {
  const call = await startWorker();
  const { WasmQuireSession } = await import('../wasm-pkg/quire_wasm.js');
  const bytes = new Uint8Array(buildMonochromePng(8001, 8000));
  const small = new Uint8Array(buildSamplePng());
  const mime = 'image/png';
  const originals = { pages: 'Map', initials: 'A', ornaments: 'Rose' };
  await call('hydrateBrowserAssets', [
    ...Object.entries(originals).map(([category, id]) => ({ category, id, mime, bytes })),
    { category: 'pages', id: 'Small', mime, bytes: small },
    { category: 'pages', id: 'Broken', mime, bytes: new Uint8Array([0]) },
  ]);
  expect(await call('listLocalAssets')).toMatchObject({
    pages: ['Map', 'Small'],
    initials: ['A'],
    initial_letters: { A: 'A' },
    ornaments: ['Rose'],
  });
  expect(await call('identifyInitials', ['A.png', 'B ornate.svg', 'init-d', 'A-B', 'Antique'])).toEqual({
    'A.png': 'A',
    'B ornate.svg': 'B',
    'init-d': 'D',
  });
  expect(await call('getAssetPreview', 'Map', 'pages')).toBeNull();

  const replay = vi.spyOn(WasmQuireSession.prototype, 'ensure_custom_asset');
  const expectCurrent = async (report: unknown) => {
    const current = await call('command', { inspect_structure: { tree_offset: 0, tree_limit: 1 } });
    expect(report).toEqual(current);
  };
  const book = new TextEncoder().encode('# Maps\n\nChapter.');
  await expectCurrent(await call('importManuscript', 'book.md', book));
  expect(replay.mock.calls.map(([id]) => id)).toEqual(['Small']);
  const archive = await call('exportProjectArchive');
  const manifest = JSON.stringify([{ filename: 'book.md', byte_offset: 0, byte_len: book.length }]);
  await expectCurrent(await call('importManuscripts', manifest, book));
  await expectCurrent(await call('loadProjectArchive', archive));
  for (const [category, id] of Object.entries(originals)) {
    await expect(
      call('registerCraftAsset', category, id.toLowerCase(), mime, small, false),
    ).rejects.toMatchObject({ errorCode: 'asset_exists' });
    expect(await call('getAssetPreview', id, category)).toBeNull();
    expect(await call('getAssetBytes', id, category)).toEqual({ mime, bytes });
  }
  expect(await call('registerCraftAsset', 'pages', 'map', mime, small, true)).toMatchObject({
    replacedId: 'Map',
  });
  expect(await call('getAssetPreview', 'map', 'pages')).toEqual({ mime, bytes: small });
  expect(await call('removeLocalAsset', 'ornaments', 'rose')).toBe('Rose');
  await expect(call('getAssetBytes', 'Rose', 'ornaments')).rejects.toMatchObject({
    errorCode: 'asset_not_found',
  });
});

it('checks stored aliases before registering a single font or any member of a ZIP', async () => {
  const call = await startWorker();
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const original = 'Book-Regular.bin';
  await call('hydrateBrowserAssets', [{ category: 'fonts', id: original, mime: 'font/ttf', bytes }]);
  const zip = new Uint8Array(buildSampleFontZip('Book'));
  for (const [name, contents] of [['Book-Regular.ttf', bytes], ['Book.zip', zip]] as const) {
    await expect(call('registerUserFont', name, contents, false)).rejects.toMatchObject({
      errorCode: 'asset_exists',
    });
    expect(await call('listLocalAssets')).toMatchObject({ fonts: [original] });
  }
  expect(await call('registerUserFont', 'Book-Regular.ttf', bytes, true)).toMatchObject({
    filenames: ['Book-Regular.ttf'],
    replacedNames: [original],
    overwroteExisting: true,
  });
  expect(await call('registerUserFont', 'Book.zip', zip, true)).toMatchObject({
    filenames: ['Book-Italic.ttf', 'Book-Regular.ttf'],
    replacedNames: [],
    overwroteExisting: true,
  });
});
