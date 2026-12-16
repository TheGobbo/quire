import { QuireError, type BookshelfEntry, type QuireClient, type SourceKind, type StructureReport } from './types';

export type ShelfKind = 'browser_storage' | 'local_bookshelf';
export type ShelfLockState = 'idle' | 'this_tab' | 'other_tab';

export interface ShelfEntry {
  id: string;
  bookKey?: string;
  title: string;
  savedAtUnix: number;
  sizeBytes: number;
  lockState: ShelfLockState;
  afterOom?: boolean;
  sourceKind?: SourceKind;
  authors?: string[];
  volumeCount?: number;
  totalWords?: number;
  pageCount?: number | null;
  checkpoints: string[];
}

export interface ShelfUsage {
  count: number;
  maxEntries: number | null;
  totalBytes: number;
}

export type ShelfListResult =
  | { kind: 'ok'; entries: ShelfEntry[]; usage: ShelfUsage }
  | { kind: 'transient_error'; error?: unknown };

export type ShelfSaveResult =
  | { kind: 'saved'; entry: ShelfEntry }
  | { kind: 'full'; maxEntries: number; count: number }
  | { kind: 'conflict' }
  | { kind: 'locked_by_other_tab' }
  | { kind: 'error'; error?: unknown };

export type ShelfReadResult =
  | { kind: 'ok'; id: string; title: string; bytes: Uint8Array }
  | { kind: 'missing' }
  | { kind: 'corrupt' }
  | { kind: 'unsupported' }
  | { kind: 'transient_error'; error?: unknown };

export type ShelfOpenResult =
  | {
      kind: 'ok';
      id: string;
      report: StructureReport;
      copiedFrom?: string;
    }
  | { kind: 'locked_by_other_tab' }
  | { kind: 'unavailable' }
  | { kind: 'corrupt' }
  | { kind: 'cancelled' }
  | { kind: 'error'; error?: unknown };

export type ShelfDeleteResult =
  | { kind: 'deleted' }
  | { kind: 'conflict' }
  | { kind: 'locked_by_other_tab' }
  | { kind: 'not_found' }
  | { kind: 'error'; error?: unknown };

/**
 * Unified persistence port across Browser Storage and Local Native Bookshelf.
 * Every method is required; runtime differences live in `kind` and `capabilities`.
 */
export interface Shelf {
  readonly kind: ShelfKind;
  readonly capabilities: {
    readonly downloadEntry: boolean;
  };
  list(): Promise<ShelfListResult>;
  save(opts: {
    id?: string;
    title: string;
    label?: string;
    sourceKind?: SourceKind;
    isStillActive?: () => boolean;
  }): Promise<ShelfSaveResult>;
  load(
    id: string,
    opts?: { checkpoint?: string; asCopy?: boolean; bookKey?: string; isLatest?: () => boolean },
  ): Promise<ShelfOpenResult>;
  download(id: string, bookKey?: string): Promise<ShelfReadResult>;
  delete(id: string, bookKey?: string): Promise<ShelfDeleteResult>;
}

export const sumShelfBytes = (entries: readonly Pick<ShelfEntry, 'sizeBytes'>[]): number =>
  entries.reduce((sum, e) => sum + e.sizeBytes, 0);

export function resolveShelfUsage(usage: ShelfUsage | null, entries: readonly ShelfEntry[]) {
  const count = usage?.count ?? entries.length;
  const maxEntries = usage?.maxEntries ?? null;
  const totalBytes = usage?.totalBytes ?? sumShelfBytes(entries);
  return { count, maxEntries, totalBytes, atCapacity: maxEntries !== null && count >= maxEntries };
}

export function formatShelfSize(
  bytes: number,
  t: (key: 'common.sizeMb' | 'bookshelf.sizeKb', params?: Record<string, string | number>) => string,
  formatNumber: (value: number, maxFrac?: number, minFrac?: number) => string,
): string {
  if (bytes >= 1024 * 1024) {
    return t('common.sizeMb', { size: formatNumber(bytes / (1024 * 1024), 1, 1) });
  }
  const kb = bytes <= 0 ? 0 : Math.max(1, Math.round(bytes / 1024));
  return t('bookshelf.sizeKb', { size: formatNumber(kb, 0) });
}

const mapNativeEntry = (e: BookshelfEntry): ShelfEntry => ({
  id: e.project_id,
  bookKey: e.book_key,
  title: e.title,
  savedAtUnix: e.saved_at_unix,
  sizeBytes: e.archive_bytes,
  lockState: 'idle',
  sourceKind: e.source_kind,
  authors: e.authors,
  volumeCount: e.volume_count,
  totalWords: e.total_words,
  pageCount: e.page_count,
  checkpoints: e.checkpoints,
});

export function createNativeShelf(client: QuireClient): Shelf {
  const titlesById = new Map<string, string>();
  const rememberEntry = (entry: ShelfEntry) => {
    titlesById.set(entry.id, entry.title);
    return entry;
  };
  const fetchAll = async () => {
    const entries = (await client.listBookshelf!()).map((e) => rememberEntry(mapNativeEntry(e)));
    return { entries, usage: { count: entries.length, maxEntries: null, totalBytes: sumShelfBytes(entries) } };
  };
  return {
    kind: 'local_bookshelf',
    capabilities: { downloadEntry: true },
    list: async () => {
      try { return { kind: 'ok', ...(await fetchAll()) }; }
      catch (error) { return { kind: 'transient_error', error }; }
    },
    save: async (opts) => {
      try { return { kind: 'saved', entry: rememberEntry(mapNativeEntry(await client.saveToBookshelf!(opts.id, opts.label))) }; }
      catch (error) { return { kind: 'error', error }; }
    },
    load: async (id, opts) => {
      try {
        const report = await client.openFromBookshelf!(id, opts?.checkpoint, opts?.bookKey);
        return opts?.isLatest && !opts.isLatest() ? { kind: 'cancelled' } : { kind: 'ok', id, report };
      } catch (error) {
        return { kind: 'error', error };
      }
    },
    download: async (id, bookKey) => {
      if (!client.downloadBookshelfArchive) return { kind: 'unsupported' };
      try {
        const bytes = await client.downloadBookshelfArchive(id, undefined, bookKey);
        return { kind: 'ok', id, title: titlesById.get(id) ?? id, bytes };
      } catch (error) {
        if (error instanceof QuireError && error.code === 'asset_not_found') {
          return { kind: 'missing' };
        }
        return { kind: 'transient_error', error };
      }
    },
    delete: async (id, bookKey) => {
      try {
        const deleted = await client.deleteFromBookshelf!(id, bookKey);
        if (deleted) titlesById.delete(id);
        return deleted ? { kind: 'deleted' } : { kind: 'not_found' };
      }
      catch (error) { return { kind: 'error', error }; }
    },
  };
}
