import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it, vi } from 'vitest';
import { LocalHttpQuireClient } from '@/client/httpClient';
import { WasmWorkerQuireClient } from '@/client/wasmClient';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { buildPagePaperSections } from '@/features/pagePaper/pagePaper.options';
import { defaultTranslator } from '@/i18n';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { walkShownFields } from '@/ui/options/useOptionsState';

const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO_ROOT = path.resolve(SRC_DIR, '../..');

function parseQuireClientMethods(): { required: string[]; optional: string[] } {
  const src = readFileSync(path.join(SRC_DIR, 'client/types.ts'), 'utf8');
  const start = src.indexOf('export interface QuireClient {');
  expect(start).toBeGreaterThan(-1);
  const end = src.indexOf('\n}', start);
  const body = src.slice(start, end);

  const required: string[] = [];
  const optional: string[] = [];
  for (const m of body.matchAll(/^\s{2}([a-zA-Z0-9_]+)(\??)\s*\(/gm)) {
    const [, name, opt] = m;
    if (opt === '?') optional.push(name);
    else required.push(name);
  }
  return { required: required.sort(), optional: optional.sort() };
}

describe('L4 Browser WASM and Local Native client parity', () => {
  const SHARED_OPTIONAL = [
    'checkLibrary',
    'getBookshelfCover',
    'getCompiledPdf',
    'importManuscriptFile',
    'importPdfFile',
    'loadProjectArchiveFile',
    'normalizeFontFilename',
    'onLibraryChange',
    'removeFonts',
    'removeLocalAsset',
    'setMaxCompilePagesOverride',
    'setMemoryProfile',
  ];
  const BROWSER_ONLY = ['onAssetStorageFailure', 'onFatalReset'];
  const NATIVE_ONLY = [
    'deleteCustomThemeCss',
    'deleteFromBookshelf',
    'downloadBookshelfArchive',
    'listBookshelf',
    'onSessionLost',
    'openFromBookshelf',
    'saveCustomThemeCss',
    'saveToBookshelf',
    'shutdownServer',
  ];

  it('implements every required and shared optional QuireClient method on both clients with exact runtime partitions', () => {
    const { required, optional } = parseQuireClientMethods();
    expect(required.length).toBeGreaterThanOrEqual(30);

    const wasmProto = WasmWorkerQuireClient.prototype as unknown as Record<string, unknown>;
    const httpProto = LocalHttpQuireClient.prototype as unknown as Record<string, unknown>;

    for (const method of [...required, ...SHARED_OPTIONAL]) {
      expect(typeof wasmProto[method], `WasmWorkerQuireClient.${method}`).toBe('function');
      expect(typeof httpProto[method], `LocalHttpQuireClient.${method}`).toBe('function');
    }

    for (const method of BROWSER_ONLY) {
      expect(typeof wasmProto[method], `WasmWorkerQuireClient.${method}`).toBe('function');
      expect(httpProto[method], `LocalHttpQuireClient.${method} should be absent`).toBeUndefined();
    }

    for (const method of NATIVE_ONLY) {
      expect(typeof httpProto[method], `LocalHttpQuireClient.${method}`).toBe('function');
      expect(wasmProto[method], `WasmWorkerQuireClient.${method} should be absent`).toBeUndefined();
    }

    const accountedOptional = [...SHARED_OPTIONAL, ...BROWSER_ONLY, ...NATIVE_ONLY].sort();
    expect(optional, 'every optional QuireClient method must be classified for L4 parity').toEqual(
      accountedOptional,
    );

    const wasm = new WasmWorkerQuireClient();
    const http = new LocalHttpQuireClient('http://127.0.0.1:7420', {
      mode: 'local_native',
      version: '2026.11.29',
      local_mcp_url: 'http://127.0.0.1:7420/mcp',
    });
    expect(wasm.info.mode).toBe('browser_wasm');
    expect(http.info.mode).toBe('local_native');
    expect(wasm.info.capabilities.bookshelf).toBe(false);
    expect(http.info.capabilities.bookshelf).toBe(true);
    expect(wasm.info.capabilities.customThemeCss).toBe(false);
    expect(http.info.capabilities.customThemeCss).toBe(true);
    expect(wasm.info.capabilities.canShutdown).toBe(false);
    expect(http.info.capabilities.canShutdown).toBe(true);
  });

  it('guards every PDF craft-asset session mutation site identically in quire.worker.ts and quire-cli', () => {
    const workerSrc = readFileSync(path.join(SRC_DIR, 'client/quire.worker.ts'), 'utf8');
    const cliAssetsSrc = readFileSync(
      path.join(REPO_ROOT, 'crates/quire-cli/src/assets/mod.rs'),
      'utf8',
    );

    // Inspect the enclosing lines of every custom-asset call in `registerCraftAsset` / `removeLocalAsset`
    // in the worker and `install_craft_asset` / `remove_asset` in the CLI, so removing any single
    // `!is_pdf()` guard fails the parity check.
    const checkEveryCallGuarded = (
      label: string,
      src: string,
      sectionStart: string,
      sectionEnd: string,
      callRe: RegExp,
      guardRe: RegExp,
      minCalls: number,
    ) => {
      const startIdx = src.indexOf(sectionStart);
      expect(startIdx, `${label}: missing section start`).toBeGreaterThan(-1);
      const endIdx = src.indexOf(sectionEnd, startIdx + sectionStart.length);
      expect(endIdx, `${label}: missing section end`).toBeGreaterThan(startIdx);
      const slice = src.slice(startIdx, endIdx);
      const lines = slice.split('\n');
      let found = 0;
      lines.forEach((line, idx) => {
        if (!callRe.test(line)) return;
        found += 1;
        const context = lines.slice(Math.max(0, idx - 8), idx + 1).join('\n');
        expect(
          guardRe.test(context),
          `${label} line ${idx + 1} (${line.trim()}) missing PDF guard`,
        ).toBe(true);
      });
      expect(found, `${label}: expected at least ${minCalls} guarded sites`).toBeGreaterThanOrEqual(
        minCalls,
      );
    };

    checkEveryCallGuarded(
      'quire.worker.ts',
      workerSrc,
      "case 'registerCraftAsset':",
      "case 'listLocalAssets':",
      /\bs\.(?:has|add|remove)_custom_asset\(/,
      /!s\.is_pdf\(\)/,
      3,
    );
    checkEveryCallGuarded(
      'crates/quire-cli/src/assets/mod.rs',
      cliAssetsSrc,
      'pub fn install_craft_asset_bytes(',
      '\n}\n',
      /\.(?:has|add|remove)_custom_asset\(/,
      /!session\.project\(\)\.is_ok_and\(\|p\| p\.is_pdf\(\)\)/,
      5,
    );
  });
});

describe('L4 can_typeset: false PDF capability gating parity', () => {
  it.each(['browser_wasm', 'local_native'] as const)(
    'enforces identical PDF capability gates on %s',
    async (mode) => {
      const mockClient = createMockClient({
        info: {
          mode,
          version: '2026.11.29',
          capabilities: {
            bookshelf: mode === 'local_native',
            localAssets: mode === 'local_native',
            localMcp: mode === 'local_native',
            customThemeCss: mode === 'local_native',
            canShutdown: mode === 'local_native',
            draftRecovery: true,
          },
        },
      });

      const handle = createStudioStore({
        createClient: async () => mockClient,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importPdf(makeFile('scan.pdf', [0x25, 0x50, 0x44, 0x46]));

      expect(store.getState().isPdfProject).toBe(true);
      expect(store.getState().capabilities.can_typeset).toBe(false);
      expect(store.getState().capabilities.can_edit_text).toBe(false);
      expect(store.getState().capabilities.can_edit_structure).toBe(false);
      expect(store.getState().ribbonTab).toBe('print');

      // Disallowed EPUB-only tabs and views must remain unreachable on PDF projects.
      store.getState().setRibbonTab('design');
      expect(store.getState().ribbonTab).toBe('print');
      store.getState().setRibbonTab('manuscript');
      expect(store.getState().ribbonTab).toBe('print');

      const viewBefore = store.getState().canvasView;
      store.getState().switchCanvasView('edit');
      expect(store.getState().canvasView).toBe(viewBefore);

      // Reading-PDF export is EPUB-only (`can_typeset: true`) and must never run for PDFs.
      const compileCallsBefore = vi.mocked(mockClient.compileBook).mock.calls.length;
      await store.getState().downloadReadingPdf();
      expect(vi.mocked(mockClient.compileBook).mock.calls.length).toBe(compileCallsBefore);

      handle.dispose();
    },
  );

  it('gates every Book Options, manuscript Page & Paper, Design, and Manuscript command in CommandPalette by capability', () => {
    const src = readFileSync(path.join(SRC_DIR, 'features/panels/CommandPalette.tsx'), 'utf8');
    const items = src.split(/\n\s*\{\s*\n\s*id:\s*'/).slice(1);
    expect(items.length).toBeGreaterThanOrEqual(30);
    // Page & Paper opens for a PDF too, without the fields only a manuscript has.
    const pdfFields = pagePaperTestIds(false);
    const manuscriptFields = pagePaperTestIds(true);

    const ungated: string[] = [];
    for (const block of items) {
      const id = /^([^']+)'/.exec(block)?.[1] ?? '<unknown>';
      const typesetGate = /requiresCapability:\s*'can_typeset'/.test(block);
      if (/\bgoBookOpt\(|goTab\('design'/.test(block) && !typesetGate) {
        ungated.push(`${id}: targets Book Options / Design without requiresCapability: 'can_typeset'`);
      }
      for (const [, testId] of block.matchAll(/\bgoPaper\(\s*'\[data-testid="([^"]+)"\]'/g)) {
        const manuscript = manuscriptFields.has(testId);
        const pdf = pdfFields.has(testId);
        if (!manuscript && !pdf) ungated.push(`${id}: Page & Paper has no field ${testId}`);
        else if (!pdf && !typesetGate) {
          ungated.push(`${id}: targets the manuscript-only ${testId} without requiresCapability: 'can_typeset'`);
        } else if (!manuscript && !/requiresPdf:\s*true/.test(block)) {
          ungated.push(`${id}: targets the PDF-only ${testId} without requiresPdf: true`);
        } else if (manuscript && pdf && typesetGate) {
          ungated.push(`${id}: hides ${testId} from a PDF, which has it`);
        }
      }
      if (/goTab\('manuscript'/.test(block)) {
        if (!/requiresCapability:\s*'can_edit_(structure|text)'/.test(block)) {
          ungated.push(`${id}: targets the Manuscript tab without a can_edit_structure or can_edit_text gate`);
        }
      }
    }
    expect(ungated).toEqual([]);
  });

  it('rejects oversized browser WASM files upfront without reading bytes while streaming native File uploads directly', async () => {
    const wasmClient = createMockClient({
      info: {
        mode: 'browser_wasm',
        version: '2026.12.20',
        capabilities: {
          bookshelf: false,
          localAssets: false,
          localMcp: false,
          customThemeCss: false,
          canShutdown: false,
          draftRecovery: false,
        },
        importBounds: { ...TEST_CONTRACT_BOUNDS.import },
      },
    });
    const wasmHandle = createStudioStore({ createClient: async () => wasmClient });
    try {
      await wasmHandle.store.getState().connectClient();
      const hugePdf = makeFile('huge.pdf', '%PDF-1.7\n');
      Object.defineProperty(hugePdf, 'size', { value: 200 * 1024 * 1024 });
      const readSpy = vi.spyOn(hugePdf, 'arrayBuffer');
      expect(await wasmHandle.store.getState().importPdf(hugePdf)).toBe(false);
      expect(readSpy).not.toHaveBeenCalled();
      expect(wasmHandle.store.getState().lastError).toBeTruthy();

      const hugeEpub = makeFile('huge.epub', 'PK\x03\x04');
      Object.defineProperty(hugeEpub, 'size', { value: 300 * 1024 * 1024 });
      const epubSpy = vi.spyOn(hugeEpub, 'arrayBuffer');
      expect(await wasmHandle.store.getState().importManuscript(hugeEpub)).toBe(false);
      expect(epubSpy).not.toHaveBeenCalled();
    } finally {
      wasmHandle.dispose();
    }

    const importPdfFile = vi.fn(async (file: File) => {
      expect(file.name).toBe('gigabyte.pdf');
      return wasmClient.importPdf(file.name, new Uint8Array());
    });
    const nativeClient = createMockClient({
      info: {
        mode: 'local_native',
        version: '2026.12.20',
        capabilities: {
          bookshelf: true,
          localAssets: true,
          localMcp: true,
          customThemeCss: true,
          canShutdown: true,
          draftRecovery: true,
        },
      },
      importPdfFile,
    });
    const nativeHandle = createStudioStore({ createClient: async () => nativeClient });
    try {
      await nativeHandle.store.getState().connectClient();
      const gigabytePdf = makeFile('gigabyte.pdf', '%PDF-1.7\n');
      Object.defineProperty(gigabytePdf, 'size', { value: 1024 * 1024 * 1024 });
      const readSpy = vi.spyOn(gigabytePdf, 'arrayBuffer');
      expect(await nativeHandle.store.getState().importPdf(gigabytePdf)).toBe(true);
      expect(importPdfFile).toHaveBeenCalledOnce();
      expect(readSpy).not.toHaveBeenCalled();
    } finally {
      nativeHandle.dispose();
    }
  });
});

/** The testIds of every Page & Paper field, shown or not, for a manuscript or a PDF. */
function pagePaperTestIds(canTypeset: boolean): Set<string> {
  const settings = makeTestVolumeSettings();
  const sections = buildPagePaperSections({
    t: defaultTranslator.t,
    formatNumber: defaultTranslator.formatNumber,
    canTypeset,
    summary: settings.imposition_summary,
    trimPresets: settings.trim_presets,
    pageFitFixes: null,
    customTrimForced: false,
    customSheetForced: false,
    onSelectSheetPreset: () => {},
    onSelectOrientation: () => {},
    onSelectTrim: () => {},
    pageFloor: { width_mm: settings.page_floor_width_mm, height_mm: settings.page_floor_height_mm },
    marginsHeld: null,
    directionNote: null,
  });
  const ids = new Set<string>();
  walkShownFields(sections, { ...settings.imposition, ...settings.layout }, ({ field }) => {
    if (field.testId) ids.add(field.testId);
  });
  return ids;
}
