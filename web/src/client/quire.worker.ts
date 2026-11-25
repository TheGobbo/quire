/// <reference lib="webworker" />
import initWasm, { WasmQuireSession, quire_version } from '../wasm-pkg/quire_wasm.js';

interface WorkerRequest {
  id: number;
  method: string;
  args: unknown[];
}

interface WorkerResponse {
  id: number;
  ok: boolean;
  result?: unknown;
  error?: string;
}

const DEFAULT_BROWSER_FONTS = [
  '/fonts/LiberationSerif-Regular.ttf',
  '/fonts/LiberationSerif-Italic.ttf',
  '/fonts/LiberationSerif-Bold.ttf',
  '/fonts/LiberationSerif-BoldItalic.ttf',
];

let session: WasmQuireSession | null = null;
const registeredUserFonts = new Set<string>();
const registeredCustomAssets: { initials: Set<string>; ornaments: Set<string> } = {
  initials: new Set(),
  ornaments: new Set(),
};

function requireSession(): WasmQuireSession {
  if (!session) {
    throw new Error('WASM session is not initialized');
  }
  return session;
}

async function handleCall(method: string, args: unknown[]): Promise<{ value: unknown; transfer?: Transferable[] }> {
  if (method === 'init') {
    await initWasm();
    session = new WasmQuireSession();
    const origin = typeof self.location?.origin === 'string' ? self.location.origin : '';
    for (const fontPath of DEFAULT_BROWSER_FONTS) {
      try {
        const resp = await fetch(`${origin}${fontPath}`);
        if (resp.ok) {
          const buf = new Uint8Array(await resp.arrayBuffer());
          session.add_font_bytes(buf);
        }
      } catch {
        // Continue loading remaining faces if one fails.
      }
    }
    return { value: { version: quire_version() } };
  }

  const s = requireSession();

  switch (method) {
    case 'importEpub': {
      const bytes = args[0] as Uint8Array;
      return { value: JSON.parse(s.import_epub(bytes)) };
    }
    case 'inspectStructure': {
      const [offset = 0, limit = 200] = args as [number?, number?];
      return { value: JSON.parse(s.inspect_structure(offset, limit)) };
    }
    case 'getVolumeSettings': {
      const [volumeId] = args as [number];
      return { value: JSON.parse(s.get_volume_settings(volumeId)) };
    }
    case 'organizeLiteraryGroup': {
      const [kind, title, memberIds] = args as [string, string, number[]];
      return {
        value: s.organize_literary_group(JSON.stringify(kind), title, JSON.stringify(memberIds)),
      };
    }
    case 'ungroupLiterary': {
      const [containerId] = args as [number];
      return { value: s.ungroup_literary(containerId) };
    }
    case 'updateNode': {
      const [nodeId, title, kind] = args as [number, string | undefined, string | undefined];
      s.update_node(nodeId, title ?? undefined, kind !== undefined ? JSON.stringify(kind) : undefined);
      return { value: undefined };
    }
    case 'setPhysicalSplits': {
      const [specs] = args as [unknown];
      return { value: JSON.parse(s.set_physical_splits(JSON.stringify(specs))) };
    }
    case 'autoSplitVolumes': {
      const [opts] = args as [
        {
          nodeIds?: number[];
          targetPages: number;
          titlePrefix?: string;
          subtitlePattern?: string;
          respectContainers: boolean;
        },
      ];
      return {
        value: JSON.parse(
          s.auto_split_volumes(
            opts.nodeIds && opts.nodeIds.length > 0 ? JSON.stringify(opts.nodeIds) : undefined,
            opts.targetPages,
            opts.titlePrefix || undefined,
            opts.subtitlePattern || undefined,
            opts.respectContainers,
          ),
        ),
      };
    }
    case 'readChapter': {
      const [nodeId, offset = 0, limit = 80] = args as [number, number?, number?];
      return { value: JSON.parse(s.read_chapter(nodeId, offset, limit)) };
    }
    case 'editBlock': {
      const [nodeId, blockIndex, newText] = args as [number, number, string];
      return { value: JSON.parse(s.edit_block(nodeId, blockIndex, newText)) };
    }
    case 'deleteBlock': {
      const [nodeId, blockIndex] = args as [number, number];
      s.delete_block(nodeId, blockIndex);
      return { value: undefined };
    }
    case 'deleteBlocks': {
      const [nodeId, indices] = args as [number, number[]];
      return { value: s.delete_blocks(nodeId, JSON.stringify(indices)) };
    }
    case 'replaceText': {
      const [opts] = args as [
        {
          scopeNodeIds?: number[];
          find: string;
          replace: string;
          caseSensitive: boolean;
          dryRun: boolean;
          includeTitles: boolean;
        },
      ];
      return {
        value: JSON.parse(
          s.replace_text(
            opts.scopeNodeIds && opts.scopeNodeIds.length > 0
              ? JSON.stringify(opts.scopeNodeIds)
              : undefined,
            opts.find,
            opts.replace,
            opts.caseSensitive,
            opts.dryRun,
            opts.includeTitles,
          ),
        ),
      };
    }
    case 'applySmartTypography': {
      const [opts] = args as [{ scopeNodeIds?: number[]; dryRun: boolean }];
      return {
        value: JSON.parse(
          s.apply_smart_typography(
            opts.scopeNodeIds && opts.scopeNodeIds.length > 0
              ? JSON.stringify(opts.scopeNodeIds)
              : undefined,
            opts.dryRun,
          ),
        ),
      };
    }
    case 'undo': {
      return { value: JSON.parse(s.undo()) };
    }
    case 'redo': {
      return { value: JSON.parse(s.redo()) };
    }
    case 'inspectImages': {
      const [volumeId] = args as [number];
      return { value: JSON.parse(s.inspect_images(volumeId)) };
    }
    case 'configureImage': {
      const [assetId, patch] = args as [string, unknown];
      s.configure_image(assetId, JSON.stringify(patch));
      return { value: undefined };
    }
    case 'getAssetBytes': {
      const [assetId] = args as [string];
      const mime = s.get_asset_mime(assetId);
      const bytes = s.get_asset_bytes(assetId);
      return { value: { mime, bytes }, transfer: [bytes.buffer] };
    }
    case 'setTypography': {
      const [volumeId, patch] = args as [number, unknown];
      return { value: JSON.parse(s.set_typography(volumeId, JSON.stringify(patch))) };
    }
    case 'setImposition': {
      const [volumeId, patch] = args as [number, unknown];
      return { value: JSON.parse(s.set_imposition(volumeId, JSON.stringify(patch))) };
    }
    case 'nudgeTrailingPages': {
      const [opts] = args as [
        { volumeId: number; maxLeadingDeltaPt: number; maxTrackingEm: number; dryRun: boolean },
      ];
      return {
        value: JSON.parse(
          s.nudge_trailing_pages(
            opts.volumeId,
            opts.maxLeadingDeltaPt,
            opts.maxTrackingEm,
            opts.dryRun,
          ),
        ),
      };
    }
    case 'previewChapterSvg': {
      const [volumeId, nodeId, maxPages = 4] = args as [number, number | undefined, number?];
      return { value: JSON.parse(s.preview_chapter_svg(volumeId, nodeId, maxPages)) };
    }
    case 'compileBook': {
      const [volumeId] = args as [number];
      const diagnostics = JSON.parse(s.compile_book(volumeId));
      const pdfBytes = s.compiled_pdf(volumeId);
      return { value: { diagnostics, pdfBytes }, transfer: [pdfBytes.buffer] };
    }
    case 'imposePdf': {
      const [volumeId] = args as [number];
      const pdfBytes = s.impose_pdf(volumeId);
      return { value: { pdfBytes, warnings: [] }, transfer: [pdfBytes.buffer] };
    }
    case 'calibrationSheetPdf': {
      const [volumeId] = args as [number | undefined];
      const pdfBytes = s.calibration_sheet_pdf(volumeId);
      return { value: pdfBytes, transfer: [pdfBytes.buffer] };
    }
    case 'exportProjectArchive': {
      const bytes = s.export_project_archive();
      return { value: bytes, transfer: [bytes.buffer] };
    }
    case 'loadProjectArchive': {
      const [bytes] = args as [Uint8Array];
      return { value: JSON.parse(s.load_project_archive(bytes)) };
    }
    case 'listFontFamilies': {
      return { value: JSON.parse(s.font_families()) };
    }
    case 'registerUserFont': {
      const [filename, bytes] = args as [string, Uint8Array];
      const faces = s.add_user_font_bytes(filename, bytes);
      if (faces === 0) {
        throw new Error('No valid TTF/OTF/TTC font faces found in file');
      }
      registeredUserFonts.add(filename);
      return { value: JSON.parse(s.font_families()) };
    }
    case 'registerCraftAsset': {
      const [category, assetId, mime, bytes] = args as [
        'initials' | 'ornaments',
        string,
        string,
        Uint8Array,
      ];
      s.add_custom_asset(assetId, mime, bytes);
      registeredCustomAssets[category].add(assetId);
      return { value: undefined };
    }
    case 'listLocalAssets': {
      const sessionCustomIds: string[] = s.has_project() ? JSON.parse(s.custom_asset_ids()) : [];
      const initials = new Set(registeredCustomAssets.initials);
      const ornaments = new Set(registeredCustomAssets.ornaments);
      for (const cid of sessionCustomIds) {
        if (!initials.has(cid) && !ornaments.has(cid)) {
          ornaments.add(cid);
        }
      }
      return {
        value: {
          fonts: Array.from(registeredUserFonts).sort(),
          initials: Array.from(initials).sort(),
          ornaments: Array.from(ornaments).sort(),
          loaded_font_families: JSON.parse(s.font_families()),
        },
      };
    }
    case 'getTraces': {
      const [clear = false] = args as [boolean?];
      const traces = JSON.parse(s.get_traces());
      if (clear) s.clear_traces();
      return { value: traces };
    }
    default:
      throw new Error(`Unknown worker method: ${method}`);
  }
}

self.onmessage = async (event: MessageEvent<WorkerRequest>) => {
  const { id, method, args } = event.data;
  try {
    const { value, transfer } = await handleCall(method, args);
    const response: WorkerResponse = { id, ok: true, result: value };
    if (transfer && transfer.length > 0) {
      self.postMessage(response, transfer);
    } else {
      self.postMessage(response);
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    const response: WorkerResponse = { id, ok: false, error: message };
    self.postMessage(response);
  }
};
