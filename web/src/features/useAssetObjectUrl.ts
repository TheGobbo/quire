import { useEffect, useRef, useState } from 'react';
import type { QuireClient } from '@/client/types';
import { useStudioSelector } from '@/state/studioStore';

export type AssetObjectUrlCategory = 'initials' | 'ornaments' | 'pages';

/**
 * Delay before calling `URL.revokeObjectURL` after a blob URL is no longer rendered.
 * Chromium resolves `blob:` image requests asynchronously across IPC, so revoking synchronously
 * on unmount, swap, or `rev` refresh races in-flight image loads and logs `net::ERR_FILE_NOT_FOUND`.
 */
export const REVOKE_DELAY_MS = 2000;

const pendingRevocations = new Set<string>();

/**
 * Schedules `URL.revokeObjectURL(url)` after `delayMs`, deduplicating by URL so each object URL
 * is revoked at most once and always eventually freed.
 */
export function scheduleRevokeObjectUrl(url: string, delayMs = REVOKE_DELAY_MS): void {
  if (!url || pendingRevocations.has(url)) return;
  pendingRevocations.add(url);
  globalThis.setTimeout(() => {
    pendingRevocations.delete(url);
    URL.revokeObjectURL(url);
  }, delayMs);
}

export interface LoadedAssetUrl {
  revision: number;
  mime: string;
  assetId: string;
  category: AssetObjectUrlCategory | undefined;
  url: string;
}

export interface AssetBytesFetcher {
  getAssetPreview: QuireClient['getAssetPreview'];
}

export interface AssetObjectUrlController {
  sync(
    client: AssetBytesFetcher | null,
    assetId: string | null | undefined,
    category: AssetObjectUrlCategory | undefined,
    rev: number,
  ): void;
  getUrl(
    assetId: string | null | undefined,
    category: AssetObjectUrlCategory | undefined,
  ): string | null;
  dispose(): void;
}

/** Undefined while a new selection loads, null when cleared or unavailable. */
export function createAssetObjectUrlController(
  onChange: (entry: LoadedAssetUrl | null | undefined) => void,
  revokeDelayMs = REVOKE_DELAY_MS,
): AssetObjectUrlController {
  let current: LoadedAssetUrl | null = null;
  let pending: AbortController | null = null;

  const retireCurrent = () => {
    if (!current) return;
    const staleUrl = current.url;
    current = null;
    scheduleRevokeObjectUrl(staleUrl, revokeDelayMs);
  };

  return {
    sync(client, assetId, category, rev) {
      pending?.abort();

      if (!client || !assetId) {
        retireCurrent();
        onChange(null);
        return;
      }

      if (current && (current.assetId !== assetId || current.category !== category)) {
        retireCurrent();
      }
      if (!current) onChange(undefined);

      pending = new AbortController();
      const { signal } = pending;
      client
        .getAssetPreview(assetId, category, signal)
        .then((bin) => {
          if (signal.aborted) return;
          if (!bin) {
            retireCurrent();
            onChange(null);
            return;
          }
          const nextUrl = URL.createObjectURL(
            new Blob([bin.bytes as BlobPart], { type: bin.mime }),
          );
          const supersededUrl = current?.url ?? null;
          current = { assetId, category, url: nextUrl, mime: bin.mime, revision: rev };
          if (supersededUrl && supersededUrl !== nextUrl) {
            scheduleRevokeObjectUrl(supersededUrl, revokeDelayMs);
          }
          onChange(current);
        })
        .catch(() => {
          if (signal.aborted) return;
          retireCurrent();
          onChange(null);
        });
    },

    getUrl(assetId, category) {
      if (!assetId || !current) return null;
      return current.assetId === assetId && current.category === category ? current.url : null;
    },

    dispose() {
      pending?.abort();
      retireCurrent();
    },
  };
}

/**
 * Loads an asset's bytes as a `blob:` URL and manages safe deferred revocation.
 *
 * - Keeps the previous valid URL displayed across `rev` bumps until the replacement loads.
 * - Immediately hides stale URLs when `assetId` or `category` changes or clears.
 * - Defers `URL.revokeObjectURL` by `REVOKE_DELAY_MS` on replacement, invalidation, or unmount
 *   so in-flight browser image loads never hit `net::ERR_FILE_NOT_FOUND`.
 */
export function useAssetPreviewUrl(
  assetId: string | null | undefined,
  category?: AssetObjectUrlCategory,
  rev = 0,
): (LoadedAssetUrl & { current: boolean }) | null | undefined {
  const client = useStudioSelector((s) => s.client);
  const assetVersion = useStudioSelector((s) => s.assetVersion);
  const [entry, setEntry] = useState<LoadedAssetUrl | null>();
  const controllerRef = useRef<AssetObjectUrlController | null>(null);

  useEffect(() => {
    void rev;
    const controller = controllerRef.current ?? createAssetObjectUrlController(setEntry);
    controllerRef.current = controller;
    controller.sync(client, assetId, category, assetVersion);
  }, [client, assetId, category, rev, assetVersion]);

  useEffect(() => {
    return () => {
      controllerRef.current?.dispose();
    };
  }, []);

  if (!client || !assetId || entry === null) return null;
  if (!entry || entry.assetId !== assetId || entry.category !== category) return undefined;
  return { ...entry, current: entry.revision === assetVersion };
}

export function useAssetObjectUrl(
  assetId: string | null | undefined,
  category?: AssetObjectUrlCategory,
  rev = 0,
): string | null {
  return useAssetPreviewUrl(assetId, category, rev)?.url ?? null;
}
