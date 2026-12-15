import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { LocalAssetListing, QuarantinedFontEntry } from '@/client/types';
import { createTranslator, I18nProvider, type LocaleMessages } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import {
  canRemoveQuarantinedFont,
  libraryFontsOutsideQuarantine,
  QuarantinedFontBanner,
} from './FontQuarantine';

const HEALTHY = 'a'.repeat(64);
const CRASHY = 'b'.repeat(64);
const ARCHIVE = 'c'.repeat(64);

function listing(overrides: Partial<LocalAssetListing>): LocalAssetListing {
  return { fonts: [], initials: [], ornaments: [], pages: [], loaded_font_families: [], ...overrides };
}

function entry(digest: string, name: string, isSystemFont = false): QuarantinedFontEntry {
  return { digest, name, is_system_font: isSystemFont };
}

describe('quarantined font listing', () => {
  it('hides a library font by digest, never one that only shares a quarantined name', () => {
    const quarantined = [entry(ARCHIVE, 'Body.ttf'), entry(CRASHY, 'Crashy.ttf')];
    expect(
      libraryFontsOutsideQuarantine(
        listing({
          fonts: ['Body.ttf', 'Crashy.ttf', 'Unknown.otf'],
          font_digests: { 'Body.ttf': HEALTHY, 'Crashy.ttf': CRASHY.toUpperCase() },
          quarantined_fonts: quarantined,
        }),
      ),
    ).toEqual(['Body.ttf', 'Unknown.otf']);

    // A host without digests falls back to the NFC case-folded name.
    expect(
      libraryFontsOutsideQuarantine(
        listing({ fonts: ['BODY.ttf', 'Other.ttf'], quarantined_fonts: quarantined }),
      ),
    ).toEqual(['Other.ttf']);
    expect(libraryFontsOutsideQuarantine(listing({ fonts: ['Body.ttf'] }))).toEqual(['Body.ttf']);
    expect(libraryFontsOutsideQuarantine(null)).toEqual([]);
  });

  it('offers Remove only for a removable host and a font that is not the OS font', () => {
    expect(canRemoveQuarantinedFont(true, entry(CRASHY, 'Crashy.ttf'))).toBe(true);
    expect(canRemoveQuarantinedFont(true, entry(CRASHY, 'Arial.ttf', true))).toBe(false);
    expect(canRemoveQuarantinedFont(false, entry(CRASHY, 'Crashy.ttf'))).toBe(false);
  });
});

describe('QuarantinedFontBanner', () => {
  async function renderBanner(quarantined: QuarantinedFontEntry[], withRemove: boolean) {
    const client = createMockClient(
      withRemove ? { removeLocalAsset: vi.fn(async () => ({ changed: true })) } : undefined,
    );
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle.store.getState().connectClient();
    handle.store.setState({ localAssets: listing({ quarantined_fonts: quarantined }) });
    // A static render reads the server snapshot, so serve the current state as that snapshot.
    const store = { ...handle.store, getInitialState: handle.store.getState };
    const html = renderToStaticMarkup(
      createElement(I18nProvider, {
        initialLocale: 'en',
        children: createElement(StudioStoreContext.Provider, {
          value: store,
          children: createElement(QuarantinedFontBanner),
        }),
      }),
    );
    handle.dispose();
    return { html, client };
  }

  it('shows Remove for a removable library font and never removes before confirmation', async () => {
    const { html, client } = await renderBanner([entry(CRASHY, 'Crashy.ttf')], true);
    expect(html).toContain('data-testid="btn-quarantined-font-reenable"');
    expect(html).toContain('data-testid="btn-quarantined-font-remove"');
    expect(client.removeLocalAsset).not.toHaveBeenCalled();
  });

  it.each([
    ['an OS font', [entry(CRASHY, 'Arial.ttf', true)], true],
    ['a host that cannot remove', [entry(CRASHY, 'Crashy.ttf')], false],
  ])('hides Remove for %s', async (_label, quarantined, withRemove) => {
    const { html } = await renderBanner(quarantined, withRemove);
    expect(html).toContain('data-testid="btn-quarantined-font-reenable"');
    expect(html).not.toContain('data-testid="btn-quarantined-font-remove"');
  });

  it('has removal confirmation copy in every locale', () => {
    const catalogs: Array<['en' | 'pt-BR' | 'es' | 'fr' | 'de', LocaleMessages | null]> = [
      ['en', null],
      ['pt-BR', ptBrMessages as LocaleMessages],
      ['es', esMessages as LocaleMessages],
      ['fr', frMessages as LocaleMessages],
      ['de', deMessages as LocaleMessages],
    ];
    const bodies = new Set<string>();
    const filename = 'Café & Serif.ttf';
    for (const [locale, messages] of catalogs) {
      const { t } = createTranslator(locale, messages);
      const title = t('fontQuarantine.removeTitle');
      const body = t('fontQuarantine.removeBody', { name: filename });
      expect(title).not.toContain('fontQuarantine.');
      expect(body.split(filename)).toHaveLength(2);
      bodies.add(body);
      expect(`${title}${body}`).not.toContain('—');
    }
    expect(bodies.size).toBe(catalogs.length);
  });
});
