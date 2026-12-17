import { readFileSync } from 'node:fs';
import { afterEach, expect, it, vi } from 'vitest';
import { VirtualIndexedDb } from './testBrowserStorage';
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
  // Test files share one module graph. The worker binds to `self` as it loads, so a copy another
  // file loaded first would answer elsewhere.
  vi.resetModules();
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

it('only issues readable decisions and preserves an unrelated purge through each transition', async () => {
  const call = await startWorker();
  const purged = 'a'.repeat(64);
  const canonical = 'b'.repeat(64);
  for (const digest of ['aa', 'g'.repeat(64), canonical]) {
    const raw = JSON.stringify({
      quarantined: [{ digest, name: 'Legacy.ttf', is_system_font: false }],
      policy_revision: 1, decisions: { [purged]: [1, 'Purged'] },
    });
    for (const method of ['reenableQuarantinedFont', 'removeQuarantinedFontRecord']) {
      const transition = call(method, raw, digest, []);
      if (digest === canonical) {
        const { state_json } = await transition;
        const roundTrip = await call('promoteDeadFontOwners', state_json, []);
        expect(JSON.parse(roundTrip.state_json).decisions[purged]).toEqual([1, 'Purged']);
      } else await expect(transition).rejects.toMatchObject({ errorCode: 'font_quarantine_storage' });
    }
  }
});

it('rejects malformed owner lists without treating live or unknown owners as dead', async () => {
  const call = await startWorker();
  const ref = { digest: 'a'.repeat(64), name: 'Book.ttf', is_system_font: false };
  const raw = JSON.stringify({ in_flight_by_owner: { live: [ref] } });
  for (const args of [[{}, []], [['live'], {}]]) {
    await expect(call('promoteDeadFontOwners', raw, ...args)).rejects.toMatchObject({ errorCode: 'invalid_input' });
  }
  const result = await call('promoteDeadFontOwners', raw, ['live'], []);
  expect(JSON.parse(result.state_json).in_flight_by_owner.live).toEqual([ref]);
});

it('keeps oversized browser originals recoverable and reserves their names without replaying them', async () => {
  const call = await startWorker();
  const { WasmQuireSession } = await import('../wasm-pkg/quire_wasm.js');
  const bytes = new Uint8Array(buildMonochromePng(8001, 8000));
  const small = new Uint8Array(buildSamplePng());
  const mime = 'image/png';
  const originals = { pages: 'Map', initials: 'A', ornaments: 'Rose' };
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  for (const category of ['pages', 'initials', 'ornaments'] as const) {
    await replaceBrowserAssets(category, [{ id: originals[category], mime, bytes }]);
  }
  await replaceBrowserAssets('pages', [
    { id: 'Small', mime, bytes: small },
    { id: 'Broken', mime, bytes: new Uint8Array([0]) },
  ]);
  await call('hydrateBrowserAssets', await loadBrowserAssets());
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

it('uses the same Rust keys and container rule for preflight, stored matches and writes', async () => {
  const call = await startWorker();
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const persisted = ['Οσ1.ttf', 'Léna.ttf', 'Name.ttf', 'NAME.ttf', 'Page View.bin'];
  await call('hydrateBrowserAssets', persisted.map((id) => ({ category: 'fonts', id, mime: 'font/ttf', bytes })));
  const targets = (await call('listLocalAssets')).font_upload_targets;
  for (const [name, target] of [
    ['ΟΣ1.ttf', 'Οσ1.ttf'], ['Ος1.ttf', undefined], ['Le\u0301na.ttf', 'Léna.ttf'],
    ['name.ttf', null], ['Page_View.ttf', 'Page View.bin'],
  ] as const) {
    const proposed = await call('normalizeFontFilename', name, bytes.slice(0, 12));
    expect(targets[proposed.key]).toBe(target);
    if (target !== undefined) {
      await expect(call('registerUserFont', name, bytes, false)).rejects.toMatchObject({ errorCode: 'asset_exists' });
    }
  }
  const zip = new Uint8Array(buildSampleFontZip('Other'));
  expect(await call('normalizeFontFilename', 'hidden.ttf', zip.slice(0, 12))).toEqual({ zip: true });
  expect(await call('ornamentUploadId', '葉.svg', '', ['Ornament'])).toBe('ornament-2');
  expect(await call('ornamentUploadId', 'x.svg', 'COM¹', [])).toBeNull();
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

it('keeps the registry, archive and peer bytes intact on a stale single, ZIP or alias removal', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const original = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const newer = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const raw = 'Book-Regular.bin';
  const font = (id: string, bytes: Uint8Array) => ({ id, bytes, mime: 'font/ttf' });
  await replaceBrowserAssets('fonts', [font(raw, original)]);
  await call('hydrateBrowserAssets', await loadBrowserAssets());
  await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
  const before = await call('listLocalAssets');
  const book = await call('archiveFontKey');
  const digest = before.font_digests[raw];
  const peer = [font(raw, newer), font('CAFÉ.ttf', original)];
  await replaceBrowserAssets('fonts', peer);
  const conflict = { errorCode: 'font_library_changed' };
  const zip = new Uint8Array(buildSampleFontZip('Book'));
  await expect(call('registerUserFont', 'Book-Regular.ttf', original, true)).rejects.toMatchObject(conflict);
  await expect(call('registerUserFont', 'Book.zip', zip, true)).rejects.toMatchObject(conflict);
  await expect(call('registerUserFont', 'Cafe\u0301.ttf', newer, true)).rejects.toMatchObject(conflict);
  await expect(call('removeLocalAsset', 'fonts', digest, [digest], [raw])).rejects.toMatchObject(conflict);
  expect(await call('listLocalAssets')).toEqual(before);
  expect(await call('archiveFontKey')).toBe(book);
  expect(await loadBrowserAssets()).toMatchObject(peer);
});

it.each(['Book.ttf', 'BOOK.ttf'])('keeps the last committed identity across quota failures and retries (%s)', async (id) => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  let call = await startWorker();
  const { loadBrowserAssets } = await import('./browserAssetStore');
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const original = 'Book.ttf';
  expect(await call('registerUserFont', original, regular, false)).toMatchObject({ stored: true });
  const oldDigest = (await call('listLocalAssets')).font_digests[original];
  db.failNext('put', 'error');
  const failed = await call('registerUserFont', id, italic, true);
  expect(failed.stored).toBe(false);
  expect(failed.extracted[0].prior).toEqual({ id: original, digest: oldDigest });
  expect((await loadBrowserAssets())[0].bytes).toEqual(regular);
  // Neither identity authorizes deleting the other half of a pending replacement.
  const pending = (await call('listLocalAssets')).font_digests[id];
  for (const digest of [oldDigest, pending]) {
    await expect(call('removeLocalAsset', 'fonts', digest, [digest], [id]))
      .rejects.toMatchObject({
        errorCode: 'font_library_changed',
        error: expect.not.stringMatching(/another (tab|window)/i),
      });
    expect((await loadBrowserAssets())[0].bytes).toEqual(regular);
    expect((await call('listLocalAssets')).font_digests[id]).toBe(pending);
  }
  if (id !== original) {
    vi.resetModules();
    call = await startWorker();
    await call('hydrateBrowserAssets', [{
      category: 'fonts', id, mime: '', bytes: italic, sessionOnly: true, prior: failed.extracted[0].prior,
    }]);
  }
  expect(await call('registerUserFont', id, italic, true)).toMatchObject({
    stored: true, supersededDigests: [oldDigest],
  });
  expect((await loadBrowserAssets()).map((entry) => entry.id)).toEqual([id]);
  // A stale quarantine record sharing the filename cannot delete the replacement.
  expect(await call('removeLocalAsset', 'fonts', oldDigest, [oldDigest], [id])).toMatchObject({
    removedNames: [],
  });
  expect((await loadBrowserAssets())[0].bytes).toEqual(italic);
});

const artwork = (id: string, color: string) => ({
  id,
  mime: 'image/svg+xml',
  bytes: new TextEncoder().encode(
    `<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><rect width="12" height="12" fill="${color}"/></svg>`,
  ),
});

it.each(['initials', 'ornaments', 'pages'] as const)(
  'protects a peer’s replacement from stale writes, renames and removals in %s',
  async (category) => {
    const db = new VirtualIndexedDb();
    vi.stubGlobal('indexedDB', db.factory);
    const call = await startWorker();
    const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
    const original = artwork('Café', 'red');
    await replaceBrowserAssets(category, [original]);
    await call('hydrateBrowserAssets', await loadBrowserAssets());
    await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
    const snapshot = () => call('command', { inspect_structure: { tree_offset: 0, tree_limit: 1 } });
    const before = await snapshot();
    const peer = artwork(original.id, 'green');
    await replaceBrowserAssets(category, [peer]);
    const alias = 'CAFE\u0301';
    const conflict = { errorCode: 'asset_library_changed' };
    for (const id of [original.id, alias]) {
      const next = artwork(id, 'blue');
      await expect(
        call('registerCraftAsset', category, id, 'image/png', next.bytes, true),
      ).rejects.toMatchObject(conflict);
      await expect(call('removeLocalAsset', category, id)).rejects.toMatchObject(conflict);
      expect(await call('getAssetBytes', original.id)).toMatchObject({ bytes: original.bytes });
      expect(await call('listLocalAssets')).toMatchObject({ [category]: [original.id] });
      expect(await loadBrowserAssets()).toMatchObject([peer]);
      expect(await snapshot()).toEqual(before);
    }
    // A disjoint write may proceed without approving the stale name.
    const fresh = artwork('Other', 'blue');
    await call('registerCraftAsset', category, fresh.id, 'image/jpeg', fresh.bytes, false);
    expect(await loadBrowserAssets()).toMatchObject([peer, fresh]);
    await expect(call('removeLocalAsset', category, original.id)).rejects.toMatchObject(conflict);
  },
);

it('keeps removed artwork pinned in every book and restores the same bytes from undo and archives', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const original = artwork('Rose', 'red');
  await replaceBrowserAssets('ornaments', [original]);
  await call('hydrateBrowserAssets', await loadBrowserAssets());
  const report = await call('importManuscript', 'book.md', new TextEncoder().encode(
    '# First\n\nBody.\n\n# Second\n\nBody.',
  ));
  const splits = report.tree.map(({ title, id }: { title: string; id: number }) => ({ title, node_ids: [id] }));
  expect(splits).toHaveLength(2);
  await call('command', { set_physical_splits: { explicit: { splits, dry_run: false } } });
  const use = (volume_id: number, scene_break_asset: string | null) =>
    call('command', { set_typography: { volume_id, patch: { scene_break_asset }, dry_run: false } });
  await use(1, original.id);
  await use(2, original.id);
  expect(await call('removeLocalAsset', 'ornaments', original.id)).toBe(original.id);
  expect(await loadBrowserAssets()).toEqual([]);
  await use(1, null);
  const secondOnly = await call('exportProjectArchive');
  await use(2, null);
  await call('command', 'undo');
  const restored = await call('exportProjectArchive');
  await call('command', 'redo');
  await call('command', 'undo');
  expect(await call('getAssetBytes', original.id)).toMatchObject({ bytes: original.bytes });
  const peer = artwork(original.id, 'green');
  await replaceBrowserAssets('ornaments', [peer]);
  for (const archive of [secondOnly, restored]) {
    vi.resetModules();
    const reopened = await startWorker();
    await reopened('hydrateBrowserAssets', await loadBrowserAssets());
    await reopened('loadProjectArchive', archive);
    expect(await reopened('getAssetBytes', original.id)).toMatchObject({ bytes: original.bytes });
    expect(await loadBrowserAssets()).toMatchObject([peer]);
  }
});

it('guards new aliases across all artwork categories without claiming font names', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const peer = artwork('Café', 'green');
  await replaceBrowserAssets('pages', [peer]);
  await replaceBrowserAssets('fonts', [artwork('Other', 'green')]);
  for (const category of ['pages', 'initials', 'ornaments']) {
    const next = artwork('CAFE\u0301', 'blue');
    await expect(
      call('registerCraftAsset', category, next.id, next.mime, next.bytes, false),
    ).rejects.toMatchObject({ errorCode: 'asset_library_changed' });
    expect(await call('removeLocalAsset', category, peer.id)).toBeNull();
  }
  const other = artwork('Other', 'blue');
  await call('registerCraftAsset', 'ornaments', other.id, 'image/png', other.bytes, false);
  expect((await loadBrowserAssets()).filter(({ category }) => category !== 'fonts')).toMatchObject([
    peer, other,
  ]);
});

it.each(['retry', 'remove', 'peer-replace', 'peer-rename', 'peer-remove'])(
  'retains the persisted artwork identity during a quota-failed rename and restart (%s)',
  async (operation) => {
    const db = new VirtualIndexedDb();
    vi.stubGlobal('indexedDB', db.factory);
    let call = await startWorker();
    const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
    const original = artwork('Rose', 'red');
    const live = artwork('ROSE', 'blue');
    const register = (entry: typeof original) =>
      call('registerCraftAsset', 'ornaments', entry.id, 'image/jpeg', entry.bytes, true);
    await register(original);
    db.failNext('put', 'error');
    const { unsaved } = await register(live);
    expect(unsaved).toMatchObject({ ...live, prior: { id: original.id } });
    expect(await loadBrowserAssets()).toMatchObject([original]);
    if (operation.startsWith('peer-')) {
      const id = operation === 'peer-rename' ? 'rose' : original.id;
      const writes = operation === 'peer-remove' ? [] : [artwork(id, 'green')];
      await replaceBrowserAssets('ornaments', writes, [original.id]);
    }
    const disk = await loadBrowserAssets();
    vi.resetModules();
    call = await startWorker();
    await call('hydrateBrowserAssets', [...disk, { ...unsaved, sessionOnly: true }]);
    expect(await call('listLocalAssets')).toMatchObject({ ornaments: [live.id] });
    expect(await call('getAssetBytes', live.id)).toMatchObject({ bytes: live.bytes });
    const remove = () => call('removeLocalAsset', 'ornaments', live.id);
    if (operation === 'retry') {
      await register(live);
      expect(await loadBrowserAssets()).toMatchObject([live]);
    } else if (operation === 'remove') {
      db.failNext('delete', 'error');
      expect(await remove()).toBeNull();
      expect(await loadBrowserAssets()).toEqual(disk);
      expect(await call('listLocalAssets')).toMatchObject({ ornaments: [live.id] });
      expect(await remove()).toBe(live.id);
      expect(await loadBrowserAssets()).toEqual([]);
    } else {
      const conflict = { errorCode: 'asset_library_changed' };
      await expect(register(live)).rejects.toMatchObject(conflict);
      await expect(remove()).rejects.toMatchObject(conflict);
      expect(await loadBrowserAssets()).toEqual(disk);
    }
  },
);

it('checks artwork in the same worker turn as the project receiving it', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets } = await import('./browserAssetStore');
  const entry = artwork('Rose', 'red');
  // Two requests waiting on one write may not both validate against an empty registry.
  const register = () => call('registerCraftAsset', 'pages', entry.id, entry.mime, entry.bytes, false);
  const [first, second] = await Promise.allSettled([register(), register()]);
  expect(first.status).toBe('fulfilled');
  expect(second).toMatchObject({ status: 'rejected', reason: { errorCode: 'asset_exists' } });
  expect(await loadBrowserAssets()).toMatchObject([entry]);
});

it.each([false, true])(
  'commits only a complete reviewed set of font files and retains undoable book faces (archive %s)',
  async (reopen) => {
    const db = new VirtualIndexedDb();
    vi.stubGlobal('indexedDB', db.factory);
    const call = await startWorker();
    const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
    await call('registerUserFont', 'Book.zip', new Uint8Array(buildSampleFontZip('Book')), false);
    await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
    if (reopen) await call('loadProjectArchive', await call('exportProjectArchive'));
    const before = await call('listLocalAssets');
    const names = before.fonts as string[];
    const key = await call('archiveFontKey');
    expect(JSON.parse(key)).toHaveLength(2);
    const inspect = () => call('command', { inspect_structure: { tree_offset: 0, tree_limit: 1 } });
    const state = await inspect();
    const remove = (targets: string[], version = state.state_version) =>
      call('removeLocalAsset', 'fonts', targets, [], names, version);
    const stored = await loadBrowserAssets();
    const unchanged = async () => {
      expect(await call('listLocalAssets')).toEqual(before);
      expect(await call('archiveFontKey')).toBe(key);
      expect(await inspect()).toEqual(state);
    };
    await expect(remove(names, state.state_version + 1)).rejects.toMatchObject({ errorCode: 'stale_preview' });
    for (const invalid of [[], [names[0], names[0]], [names[0], '../unsafe.ttf'], [...names, 'Absent.ttf']]) {
      await expect(remove(invalid)).rejects.toMatchObject({ errorCode: expect.any(String) });
    }
    await unchanged();
    for (const targets of [names, [...names].reverse()]) {
      const peer = { id: targets[1], mime: 'font/ttf', bytes: stored.find((f) => f.id === targets[0])!.bytes };
      await replaceBrowserAssets('fonts', [peer]);
      await expect(remove(targets)).rejects.toMatchObject({ errorCode: 'font_library_changed' });
      await unchanged();
      expect((await loadBrowserAssets()).map((f) => f.id).sort()).toEqual(names);
      expect((await loadBrowserAssets()).find((f) => f.id === peer.id)).toMatchObject(peer);
      await replaceBrowserAssets('fonts', stored);
    }
    for (const mode of ['throw', 'error'] as const) {
      db.failNext('delete', mode);
      await expect(remove(names)).rejects.toMatchObject({ errorCode: 'io_error' });
      await unchanged();
      expect(await loadBrowserAssets()).toEqual(stored);
    }
    const result = await remove(names);
    expect(result.removedNames).toEqual(names);
    expect(result.state_version).toEqual((await inspect()).state_version);
    expect(await loadBrowserAssets()).toEqual([]);
    expect((await call('listLocalAssets')).fonts).toEqual([]);
    // The typography write may fail after storage commits. The project is still portable.
    expect(await call('archiveFontKey')).toBe(key);
    const pending = await call('exportProjectArchive');
    await call('command', { set_typography: { volume_id: 1, patch: { font_family: 'Other' }, dry_run: false } });
    expect(await call('archiveFontKey')).toBe('[]');
    await call('command', 'undo');
    expect(await call('archiveFontKey')).toBe(key);
    await call('command', 'redo');
    expect(await call('archiveFontKey')).toBe('[]');
    await call('loadProjectArchive', pending);
    expect(await call('archiveFontKey')).toBe(key);
    await call('closeProject');
    expect((await call('listLocalAssets')).loaded_font_families).toEqual([]);
  },
);

it.each([false, true])('keeps a disabled font decision scoped to its bytes in storage (reversed %s)', async (reversed) => {
  vi.stubGlobal('indexedDB', new VirtualIndexedDb().factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const { font_bytes_digest } = await import('../wasm-pkg/quire_wasm.js');
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const digest = font_bytes_digest(regular);
  const alias = digest.toUpperCase();
  const files = [{ id: 'Book.ttf', bytes: regular }, { id: alias, bytes: italic }];
  if (reversed) files.reverse();
  const entries = files.map(({ id, bytes }) => ({ name: id, digest: font_bytes_digest(bytes), is_system_font: false }));
  const raw = JSON.stringify({ quarantined: entries });
  await replaceBrowserAssets('fonts', files.map((file) => ({ ...file, mime: 'font/ttf' })));
  await call('hydrateBrowserAssets', await loadBrowserAssets(), entries.map((entry) => entry.digest));
  const names = files.map((file) => file.id);
  const other = entries.find((entry) => entry.name === alias)!;
  const query = reversed ? alias : digest;
  const approval = await call('reenableQuarantinedFont', raw, query, files);
  expect(approval.reenabled.digest).toBe(digest);
  expect(approval.quarantined).toEqual([other]);
  const purge = await call('removeQuarantinedFontRecord', raw, query);
  expect(purge.quarantined).toEqual([other]);
  expect(JSON.parse(purge.state_json).decisions).toEqual({ [digest]: [1, 'Purged'] });
  for (const approved of [[], [digest]]) {
    const result = await call('removeLocalAsset', 'fonts', query, approved, names);
    expect(result.removedNames).toEqual(approved.length ? ['Book.ttf'] : []);
    expect(result.removedDigests).toEqual(approved);
  }
  const stored = await loadBrowserAssets();
  expect(stored.map((entry) => entry.id)).toEqual([alias]);
  expect(font_bytes_digest(stored[0].bytes)).toBe(other.digest);
});

it('refuses an ambiguous disabled name before changing the browser library', async () => {
  vi.stubGlobal('indexedDB', new VirtualIndexedDb().factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const { font_bytes_digest } = await import('../wasm-pkg/quire_wasm.js');
  const files = [
    { id: 'Café.ttf', bytes: new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf')) },
    { id: 'CAFE\u0301.TTF', bytes: new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf')) },
  ];
  const entries = files.map(({ id, bytes }) => ({ name: id, digest: font_bytes_digest(bytes), is_system_font: false }));
  const raw = JSON.stringify({ quarantined: entries });
  await replaceBrowserAssets('fonts', files.map((file) => ({ ...file, mime: 'font/ttf' })));
  await call('hydrateBrowserAssets', await loadBrowserAssets(), entries.map((entry) => entry.digest));
  const names = files.map((file) => file.id);
  for (const method of ['reenableQuarantinedFont', 'removeQuarantinedFontRecord']) {
    await expect(call(method, raw, 'café.ttf', files)).rejects.toMatchObject({ errorCode: 'invalid_input' });
  }
  await expect(call('removeLocalAsset', 'fonts', 'café.ttf', [], names)).rejects.toMatchObject({ errorCode: 'invalid_input' });
  expect((await loadBrowserAssets()).map((file) => file.id).sort()).toEqual(names.sort());
});

it('does not forget a persistent font when a deletion fails, including quarantine requests', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets } = await import('./browserAssetStore');
  const name = 'Book.ttf';
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  await call('registerUserFont', name, bytes, false);
  const before = await call('listLocalAssets');
  const digest = before.font_digests[name];
  for (const target of [name, digest]) {
    db.failNext('delete', 'error');
    await expect(
      call('removeLocalAsset', 'fonts', target, target === digest ? [digest] : [], [name]),
    ).rejects.toMatchObject({ errorCode: 'io_error' });
    expect(await call('listLocalAssets')).toEqual(before);
    expect((await loadBrowserAssets()).map((f) => f.id)).toEqual([name]);
  }
});

it('guards normalized aliases on deletion and never purges an ordinary archived copy', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const name = 'Café.ttf';
  const alias = 'CAFE\u0301.ttf';
  await call('registerUserFont', name, bytes, false);
  await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
  await call('loadProjectArchive', await call('exportProjectArchive'));
  const key = await call('archiveFontKey');
  const digest = (await call('listLocalAssets')).font_digests[name];
  await replaceBrowserAssets('fonts', [{ id: alias, bytes, mime: 'font/ttf' }]);
  await expect(call('removeLocalAsset', 'fonts', [name], [], [name])).rejects.toMatchObject({
    errorCode: 'font_library_changed',
  });
  expect(await call('archiveFontKey')).toBe(key);
  expect((await loadBrowserAssets()).map((f) => f.id).sort()).toEqual([alias, name]);
  await replaceBrowserAssets('fonts', [], [alias]);
  const removed = await call('removeLocalAsset', 'fonts', name, [], [name]);
  expect(removed).toMatchObject({ removedNames: [name], removedDigests: [], removedArchive: false });
  await call('rebuildUserFonts', []);
  expect(await call('archiveFontKey')).toBe(key);
  // A bare digest is insufficient without the matching quarantine record.
  expect(await call('removeLocalAsset', 'fonts', digest, [], [])).toMatchObject({ removedArchive: false });
  expect(await call('archiveFontKey')).toBe(key);
  await call('setQuarantinedFontDigests', [digest]);
  expect(await call('removeLocalAsset', 'fonts', digest, [digest], [])).toMatchObject({
    removedArchive: true, removedDigests: [digest],
  });
  expect(await call('archiveFontKey')).toBe('[]');
});

it('keeps session-only fonts removable when persistent storage is unavailable', async () => {
  const db = new VirtualIndexedDb();
  db.outage = 'error';
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const result = await call('registerUserFont', 'Book.zip', new Uint8Array(buildSampleFontZip()), false);
  expect(result.stored).toBe(false);
  const names = result.filenames;
  expect(await call('removeLocalAsset', 'fonts', names, [], names)).toMatchObject({ removedNames: names });
  expect((await call('listLocalAssets')).fonts).toEqual([]);
});

it.each(['Café.ttf', 'CAFE\u0301.TTF'])(
  'keeps a book portable across ordinary filename removal and registry rebuild (%s)',
  async (query) => {
    const db = new VirtualIndexedDb();
    vi.stubGlobal('indexedDB', db.factory);
    const call = await startWorker();
    const { loadBrowserAssets } = await import('./browserAssetStore');
    const name = 'Café.ttf';
    const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
    await call('registerUserFont', name, bytes, false);
    await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
    const key = await call('archiveFontKey');
    expect(JSON.parse(key)).toHaveLength(1);
    const remove = () => call('removeLocalAsset', 'fonts', query, [], [name]);
    db.failNext('delete', 'error');
    await expect(remove()).rejects.toMatchObject({ errorCode: 'io_error' });
    expect(await call('archiveFontKey')).toBe(key);
    expect(await remove()).toMatchObject({ removedNames: [name], removedArchive: false });
    expect(await loadBrowserAssets()).toEqual([]);
    await call('rebuildUserFonts', []);
    expect(await call('archiveFontKey')).toBe(key);
    await call('loadProjectArchive', await call('exportProjectArchive'));
    expect(await call('archiveFontKey')).toBe(key);
    await call('closeProject');
    expect((await call('listLocalAssets')).loaded_font_families).toEqual([]);
  },
);

it.each(['remove', 'replace'])('rejects a stale quarantine %s when a peer added the same bytes under a new name', async (action) => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const id = 'Book.ttf';
  await call('registerUserFont', id, regular);
  const digest = (await call('listLocalAssets')).font_digests[id];
  await call('setQuarantinedFontDigests', [digest], [{ id, bytes: regular }]);
  const change = () => action === 'remove'
    ? call('removeLocalAsset', 'fonts', digest, [digest], [id])
    : call('registerUserFont', id, italic, true);
  const alias = 'Different.ttf';
  await replaceBrowserAssets('fonts', [{ id: alias, bytes: regular, mime: 'font/ttf' }]);
  const before = await loadBrowserAssets();
  await expect(change()).rejects.toMatchObject({ errorCode: 'font_library_changed' });
  expect(await loadBrowserAssets()).toEqual(before);
  expect((await call('listLocalAssets')).font_digests[id]).toBe(digest);
  // A disjoint write with the same extension must not block this transaction.
  await replaceBrowserAssets('fonts', [{ id: alias, bytes: italic, mime: 'font/ttf' }]);
  await change();
  expect((await loadBrowserAssets()).find((file) => file.id === alias)?.bytes).toEqual(italic);
});

it.each(['book', 'alias', 'none'])('retires a replaced quarantine only after its last copy is gone (%s)', async (copy) => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const id = 'Book.ttf';
  await call('registerUserFont', id, regular);
  const digest = (await call('listLocalAssets')).font_digests[id];
  const files = [{ id, bytes: regular }];
  if (copy === 'alias') {
    await call('registerUserFont', 'Copy.ttf', regular);
    files.push({ id: 'Copy.ttf', bytes: regular });
  } else if (copy === 'book') {
    await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
    await call('loadProjectArchive', await call('exportProjectArchive'));
  }
  await call('setQuarantinedFontDigests', [digest], files);
  const result = await call('registerUserFont', id, italic, true);
  expect(result.supersededDigests).toEqual(copy === 'none' ? [digest] : []);
});

it('fails closed if a digest removal cannot inspect a peer library, even with no local file', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets, replaceBrowserAssets } = await import('./browserAssetStore');
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const id = 'Book.ttf';
  await call('registerUserFont', id, bytes);
  const digest = (await call('listLocalAssets')).font_digests[id];
  await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
  await call('loadProjectArchive', await call('exportProjectArchive'));
  await call('removeLocalAsset', 'fonts', id, [], [id]);
  await call('setQuarantinedFontDigests', [digest]);
  const key = await call('archiveFontKey');
  await replaceBrowserAssets('fonts', [{ id: 'Other.ttf', bytes, mime: 'font/ttf' }]);
  const purge = () => call('removeLocalAsset', 'fonts', digest, [digest], []);
  for (const op of ['getAll', 'get'] as const) {
    db.failNext(op, 'error');
    await expect(purge()).rejects.toMatchObject({ errorCode: 'io_error' });
    expect(await call('archiveFontKey')).toBe(key);
  }
  await expect(purge()).rejects.toMatchObject({ errorCode: 'font_library_changed' });
  expect((await loadBrowserAssets()).map((row) => row.id)).toEqual(['Other.ttf']);
});

it('never retires a quarantine for a session-only replacement after a storage read fails', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const { loadBrowserAssets } = await import('./browserAssetStore');
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const id = 'Book.ttf';
  await call('registerUserFont', id, regular);
  const digest = (await call('listLocalAssets')).font_digests[id];
  await call('setQuarantinedFontDigests', [digest], [{ id, bytes: regular }]);
  db.failNext('getAll', 'error');
  const change = await call('registerUserFont', id, italic, true);
  expect(change).toMatchObject({ stored: false, supersededDigests: [] });
  expect((await loadBrowserAssets())[0].bytes).toEqual(regular);
  expect(change.extracted[0].prior).toEqual({ id, digest });
});

it.each([false, true])('retains and explicitly lifts only the book copy after a peer purge (observed first %s)', async (seen) => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const id = 'Original.ttf';
  const files = [{ id, bytes }, { id: 'Alias.ttf', bytes }];
  for (const file of files) await call('registerUserFont', file.id, file.bytes);
  const digest = (await call('listLocalAssets')).font_digests[id];
  await call('importManuscript', 'book.md', new TextEncoder().encode('# Book\n\nBody.'));
  await call('loadProjectArchive', await call('exportProjectArchive'));
  expect((await call('activeUserFontRefs', 1, []))).toContainEqual(expect.objectContaining({ digest }));
  const entry = { digest, name: id, is_system_font: false };
  const blocked = await call('promoteDeadFontOwners', JSON.stringify({ in_flight: [entry] }), [], []);
  const purge = await call('removeQuarantinedFontRecord', blocked.state_json, digest);
  if (seen) {
    await call('reconcileFontQuarantine', blocked.state_json, '{}', files, 1);
    expect(await call('activeUserFontRefs', 1, [])).toEqual([]);
  }

  const change = await call('reconcileFontQuarantine', purge.state_json, seen ? blocked.state_json : '{}', files, 2);
  expect(change.removed.sort()).toEqual(['Alias.ttf', id]);
  expect(await call('activeUserFontRefs', 1, [])).toEqual([]);
  const archive = await call('exportProjectArchive');
  await call('loadProjectArchive', archive);
  const disabled = await call('listLocalAssets', purge.state_json);
  expect(disabled.fonts).toEqual([]);
  expect(disabled.quarantined_fonts).toEqual([expect.objectContaining({ digest })]);
  expect(await call('activeUserFontRefs', 1, [])).toEqual([]);

  const { font_bytes_digest } = await import('../wasm-pkg/quire_wasm.js');
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const alias = { ...entry, digest: font_bytes_digest(italic), name: digest.toUpperCase() };
  const heldName = disabled.quarantined_fonts[0].name;
  const alongside = (name: string) => JSON.stringify({
    ...JSON.parse(purge.state_json), quarantined: [{ ...alias, name }],
  });
  const reviewed = alongside(alias.name);
  for (const method of ['reenableQuarantinedFont', 'removeQuarantinedFontRecord']) {
    await expect(call(method, alongside(heldName), heldName, [])).rejects.toMatchObject({ errorCode: 'invalid_input' });
    const decision = await call(method, reviewed, alias.name, []);
    expect(decision.quarantined).toEqual([alias]);
    expect(Object.keys(JSON.parse(decision.state_json).decisions)).toEqual([digest]);
  }
  const approval = await call('reenableQuarantinedFont', purge.state_json, digest, []);
  expect(approval.reenabled.digest).toBe(digest);
  // A candidate alone is insufficient if its browser write is refused.
  expect(await call('activeUserFontRefs', 1, [])).toEqual([]);
  await call('reconcileFontQuarantine', approval.state_json, purge.state_json, [], 3);
  expect((await call('listLocalAssets', approval.state_json)).quarantined_fonts).toEqual([]);
  expect(await call('activeUserFontRefs', 1, [])).toContainEqual(expect.objectContaining({ digest }));
});

it('expires only changed replacement and family targets, preserving disjoint siblings', async () => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const regular = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const italic = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Italic.ttf'));
  const bold = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Bold.ttf'));
  const files = [{ id: 'One.ttf', bytes: regular }, { id: 'Two.ttf', bytes: italic }];
  for (const font of files) await call('registerUserFont', font.id, font.bytes);
  const initial = await call('listLocalAssets');
  const digest = initial.font_digests['One.ttf'];
  const entry = { digest, name: 'One.ttf', is_system_font: false };
  const { state_json: raw } = await call('promoteDeadFontOwners', JSON.stringify({ in_flight: [entry] }), [], []);
  await call('reconcileFontQuarantine', raw, '{}', files, 1);
  const changed = { errorCode: 'font_library_changed' };
  await expect(call('registerUserFont', 'ONE.ttf', bold, true, raw, 0)).rejects.toMatchObject(changed);
  await expect(call('removeLocalAsset', 'fonts', ['One.ttf', 'Two.ttf'], [], files.map((f) => f.id), undefined, 0))
    .rejects.toMatchObject(changed);
  expect((await call('listLocalAssets', raw)).font_digests).toEqual(initial.font_digests);
  expect(await call('registerUserFont', 'Two.ttf', bold, true, raw, 0)).toMatchObject({ stored: true });
  const replaced = await call('registerUserFont', 'One.ttf', bold, true, raw);
  expect(replaced.supersededDigests).toEqual([digest]);
  const purge = await call('removeQuarantinedFontRecord', raw, digest);
  await call('reconcileFontQuarantine', purge.state_json, raw, files.map(({ id }) => ({ id, bytes: bold })), 2);
  expect(await call('registerUserFont', 'Two.ttf', italic, true, purge.state_json, 1))
    .toMatchObject({ stored: true });
});

it.each(['single', 'ZIP'])('allows a fresh %s admission after a complete purge', async (kind) => {
  const db = new VirtualIndexedDb();
  vi.stubGlobal('indexedDB', db.factory);
  const call = await startWorker();
  const bytes = new Uint8Array(readFileSync('public/fonts/LiberationSerif-Regular.ttf'));
  const { font_bytes_digest } = await import('../wasm-pkg/quire_wasm.js');
  const digest = font_bytes_digest(bytes);
  const raw = JSON.stringify({ quarantined: [{ name: 'Original.ttf', digest, is_system_font: false }] });
  const purge = await call('removeQuarantinedFontRecord', raw, digest);
  await call('reconcileFontQuarantine', purge.state_json, '{}', [], 1);
  const zip = kind === 'ZIP';
  const name = zip ? 'Fresh.zip' : 'Fresh.ttf';
  const payload = zip ? new Uint8Array(buildSampleFontZip('Fresh')) : bytes;
  await expect(call('registerUserFont', name, payload, false, purge.state_json, 0))
    .rejects.toMatchObject({ errorCode: 'font_library_changed' });
  const registered = await call('registerUserFont', name, payload, false, purge.state_json);
  expect(registered.stored).toBe(true);
  const files = registered.extracted.map((f: { filename: string; bytes: Uint8Array }) => ({
    id: f.filename, bytes: f.bytes,
  }));
  await call('reconcileFontQuarantine', registered.installedPolicy, purge.state_json, files, 2);
  const loaded = await call('listLocalAssets', registered.installedPolicy);
  expect(loaded.quarantined_fonts).toEqual([]);
  expect(loaded.font_families[zip ? 'Fresh-Regular.ttf' : name]).toContain('Liberation Serif');
});
