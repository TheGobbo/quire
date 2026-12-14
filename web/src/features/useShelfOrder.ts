import { useMemo, useSyncExternalStore } from 'react';
import type { ShelfEntry } from '@/client/shelf';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';

export type ShelfOrder = 'recent' | 'custom';

interface OrderPreference {
  mode: ShelfOrder;
  ids: string[];
}

const changed = 'quire:shelf-order';
const defaultOrder: OrderPreference = { mode: 'recent', ids: [] };

function subscribe(refresh: () => void) {
  // Storage events only reach other tabs. The landing shelf stays mounted behind Manage.
  window.addEventListener('storage', refresh);
  window.addEventListener(changed, refresh);
  return () => {
    window.removeEventListener('storage', refresh);
    window.removeEventListener(changed, refresh);
  };
}

function read(key: string) {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function parseOrder(raw: string | null): OrderPreference {
  if (!raw) return defaultOrder;
  try {
    const { mode, ids } = JSON.parse(raw);
    if (
      (mode === 'recent' || mode === 'custom') &&
      Array.isArray(ids) && ids.every((id) => typeof id === 'string') &&
      new Set(ids).size === ids.length
    ) return { mode, ids };
  } catch {
    // A corrupt preference must never stop a book appearing on the shelf.
  }
  return defaultOrder;
}

/** The shelf itself stays chronological, including for recovery after a crash. */
export function orderShelf(entries: readonly ShelfEntry[], { mode, ids }: OrderPreference): ShelfEntry[] {
  const ranks = new Map(ids.map((id, i) => [id, i]));
  return [...entries].sort((a, b) => {
    if (mode === 'recent') return b.savedAtUnix - a.savedAtUnix || a.id.localeCompare(b.id);
    // New arrivals follow the arranged books. Editing a book never changes its manual position.
    return (ranks.get(a.id) ?? ids.length) - (ranks.get(b.id) ?? ids.length) || a.id.localeCompare(b.id);
  });
}

export function useShelfOrder(entries: ShelfEntry[], native: boolean) {
  const { t } = useI18n();
  const pushToast = useStudioSelector((s) => s.pushToast);
  const key = native ? 'quire.shelfOrder.native' : 'quire.shelfOrder.browser';
  const raw = useSyncExternalStore(subscribe, () => read(key), () => null);
  const preference = useMemo(() => parseOrder(raw), [raw]);
  const ordered = useMemo(() => orderShelf(entries, preference), [entries, preference]);

  const save = (mode: ShelfOrder, ids: string[]) => {
    try {
      window.localStorage.setItem(key, JSON.stringify({ mode, ids }));
      window.dispatchEvent(new Event(changed));
      return true;
    } catch {
      pushToast('warn', t('bookshelf.orderFailed'));
      return false;
    }
  };

  return {
    ordered,
    mode: preference.mode,
    setMode(mode: ShelfOrder) {
      // Switching to Recent and back restores the arrangement. On first use, start as shown.
      const custom = preference.mode === 'custom' || preference.ids.length === 0
        ? ordered
        : orderShelf(entries, { mode: 'custom', ids: preference.ids });
      save(mode, custom.map((entry) => entry.id));
    },
    move(index: number, by: -1 | 1) {
      const to = index + by;
      const ids = ordered.map((entry) => entry.id);
      if (!ids[index] || !ids[to]) return false;
      [ids[index], ids[to]] = [ids[to], ids[index]];
      return save('custom', ids);
    },
  };
}
