import { vi } from 'vitest';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import type { RibbonTabId, StudioStore } from '@/state/studioStore';
import { type CommandItem, paletteCommands, type PaletteContext } from './CommandPalette';

export interface PaletteTarget {
  id: string;
  needs: CommandItem['needs'];
  place: RibbonTabId | 'bookOptions' | 'filePicker' | 'imposeOptions' | 'pagePaper' | 'signatures';
  /** The control the beacon lands on, when the command names one. */
  testId?: string;
}

/**
 * Runs every command against recorders, with each Studio state it depends on both off and on,
 * and lists every place they open.
 */
export function runPaletteCommands(): PaletteTarget[] {
  const { store, dispose } = createStudioStore({ localStorage: null, sessionStorage: null });
  const targets: PaletteTarget[] = [];
  for (const on of [false, true]) {
    let current: CommandItem;
    const land = (place: PaletteTarget['place'], selector?: string) => {
      const testId = selector && /^\[data-testid="([^"]+)"\]$/.exec(selector)?.[1];
      if (selector && !testId) throw new Error(`${current.id} targets ${selector}`);
      targets.push({ id: current.id, needs: current.needs, place, testId });
    };
    const recorders: Partial<StudioStore> = {
      setRibbonTab: (tab) => land(tab),
      setBookOptionsOpen: (open) => {
        if (open) land('bookOptions');
      },
      pulseSpotlight: (selector) => land('bookOptions', selector ?? undefined),
    };
    const { layout, ...settings } = makeTestVolumeSettings();
    const volumeSettings = { ...settings, layout: { ...layout, scene_break_asset: on ? 'divider' : null } };
    const studio = new Proxy({ ...store.getState(), volumeSettings }, {
      get(state, key: keyof StudioStore) {
        if (recorders[key]) return recorders[key];
        return typeof state[key] === 'function' ? () => undefined : state[key];
      },
    });
    const context: PaletteContext = {
      t: (key) => key,
      tp: (key) => key,
      view: {
        isLocalBookshelf: on,
        draftCount: on ? 1 : 0,
        customSignatures: on,
        inlineChapterGap: on,
        duplexMode: undefined,
        sewingEnabled: on,
      },
      studio: () => studio,
      openTab: land,
      openImposeOptions: (selector) => land('imposeOptions', selector),
      openSignatures: (selector) => land('signatures', selector),
      openPagePaper: (target) => land('pagePaper', target?.selector),
      toggleTheme: () => {},
    };
    // A file picker clicks the ribbon's own input, which only the page has.
    vi.stubGlobal('document', { querySelector: (selector: string) => void land('filePicker', selector) });
    for (current of paletteCommands(context)) {
      for (const mark of ['fold', 'trim', 'collation']) current.run([mark]);
    }
    vi.unstubAllGlobals();
  }
  dispose();
  return targets;
}
