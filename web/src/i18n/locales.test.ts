import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  createTranslator,
  dateFormat,
  detectInitialLocale,
  interpolate,
  landingHrefFor,
  type LocaleMessages,
  type LocaleMeta,
  matchLocale,
  numberFormat,
  pluralCategory,
  resolveLocale,
  STORAGE_KEY,
  SUPPORTED_LOCALES,
} from './index';

type JsonModule = { default: unknown };

const studioModules = import.meta.glob<JsonModule>('./locales/*.json', { eager: true });
const landingModules = import.meta.glob<JsonModule>('./landing/*.json', { eager: true });

const PLURAL_CATEGORIES = ['zero', 'one', 'two', 'few', 'many', 'other'] as const;
const PLACEHOLDER_RE = /\{([a-zA-Z0-9_]+)\}/g;
const LANDING_SEO_ANCHORS = ['Bookbinder-JS', 'bookbinding js', 'bookbind js'];

function codeOf(path: string): string {
  return path.replace(/^.*\//, '').replace(/\.json$/, '');
}

function catalogsByCode(modules: Record<string, JsonModule>): Map<string, unknown> {
  return new Map(Object.entries(modules).map(([path, mod]) => [codeOf(path), mod.default]));
}

/** Flattens nested objects to dotted keys, so landing catalogs may nest sections. */
function flatten(value: unknown, prefix = '', out: Record<string, unknown> = {}): Record<string, unknown> {
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    for (const [k, v] of Object.entries(value)) flatten(v, prefix ? `${prefix}.${k}` : k, out);
  } else {
    out[prefix] = value;
  }
  return out;
}

function placeholders(template: string): string[] {
  return [...new Set([...template.matchAll(PLACEHOLDER_RE)].map((m) => m[1]))].sort();
}

/** Text left after removing valid `{name}` placeholders must hold no stray brace. */
function hasValidPlaceholderSyntax(template: string): boolean {
  const rest = template.replace(PLACEHOLDER_RE, '');
  return !rest.includes('{') && !rest.includes('}');
}

function pluralBases(keys: Iterable<string>): Set<string> {
  const bases = new Set<string>();
  for (const key of keys) {
    const dot = key.lastIndexOf('.');
    const suffix = key.slice(dot + 1);
    if (dot > 0 && (PLURAL_CATEGORIES as readonly string[]).includes(suffix)) {
      bases.add(key.slice(0, dot));
    }
  }
  return bases;
}

function expectWellFormedCatalog(name: string, catalog: Record<string, unknown>) {
  for (const [key, value] of Object.entries(catalog)) {
    expect(typeof value, `${name}: ${key} must be a string`).toBe('string');
    expect((value as string).trim(), `${name}: ${key} must not be empty`).not.toBe('');
    expect(hasValidPlaceholderSyntax(value as string), `${name}: ${key} has a malformed placeholder`).toBe(
      true,
    );
  }
}

function expectParity(
  name: string,
  reference: Record<string, unknown>,
  catalog: Record<string, unknown>,
) {
  const refKeys = Object.keys(reference);
  const keys = Object.keys(catalog);
  const missing = refKeys.filter((k) => !(k in catalog));
  const extra = keys.filter((k) => !(k in reference));
  expect(missing, `${name}: keys missing versus en`).toEqual([]);
  expect(extra, `${name}: keys absent from en`).toEqual([]);
  const mismatched = refKeys.filter(
    (k) =>
      typeof catalog[k] === 'string' &&
      placeholders(reference[k] as string).join(',') !== placeholders(catalog[k] as string).join(','),
  );
  expect(mismatched, `${name}: placeholder sets differ from en`).toEqual([]);
}

const studio = catalogsByCode(studioModules);
const en = flatten(studio.get('en'));
const translatedStudio = [...studio.entries()].filter(([code]) => code !== 'en');

describe('en.json', () => {
  it('is a flat catalog of non-empty strings with valid placeholders', () => {
    expect(studio.get('en')).toEqual(en);
    expect(Object.keys(en).length).toBeGreaterThan(0);
    expectWellFormedCatalog('en', en);
  });

  it('gives every plural base both .one and .other', () => {
    for (const base of pluralBases(Object.keys(en))) {
      expect(en, `${base}.one`).toHaveProperty([`${base}.one`]);
      expect(en, `${base}.other`).toHaveProperty([`${base}.other`]);
    }
  });
});

describe('translated Studio catalogs', () => {
  it('match SUPPORTED_LOCALES one-to-one', () => {
    const registered = SUPPORTED_LOCALES.map((l) => l.code).filter((c) => c !== 'en').sort();
    const files = translatedStudio.map(([code]) => code).sort();
    expect(files).toEqual(registered);
  });

  for (const [code, raw] of translatedStudio) {
    it(`${code}.json is complete and consistent with en.json`, () => {
      const catalog = raw as Record<string, unknown>;
      expect(flatten(catalog), `${code}: catalog must be flat`).toEqual(catalog);
      expectWellFormedCatalog(code, catalog);
      expectParity(code, en, catalog);
      for (const base of pluralBases(Object.keys(en))) {
        expect(catalog, `${code}: ${base}.one`).toHaveProperty([`${base}.one`]);
        expect(catalog, `${code}: ${base}.other`).toHaveProperty([`${base}.other`]);
      }
    });
  }
});

describe('landing catalogs', () => {
  const landing = catalogsByCode(landingModules);
  const landingEn = landing.has('en') ? flatten(landing.get('en')) : null;
  const all = [...landing.entries()].map(([code, raw]) => [code, flatten(raw)] as const);

  // Landing catalogs are optional; every one present is checked automatically.
  for (const [code, catalog] of all) {
    const title = code === 'en' ? 'is well formed' : 'is well formed and matches landing/en.json';
    it(`landing/${code}.json ${title}`, () => {
      expectWellFormedCatalog(`landing/${code}`, catalog);
      if (landingEn && code !== 'en') expectParity(`landing/${code}`, landingEn, catalog);
      const text = Object.values(catalog).join('\n').toLowerCase();
      for (const anchor of LANDING_SEO_ANCHORS) {
        expect(text, `landing/${code}: SEO anchor "${anchor}"`).toContain(anchor.toLowerCase());
      }
    });
  }

  it('has an en.json whenever any landing catalog exists', () => {
    if (landing.size > 0) expect(landingEn).not.toBeNull();
  });
});

describe('locale resolution', () => {
  const meta = (code: string): LocaleMeta => ({ code, label: code, dir: 'ltr', landingPath: '/' });
  const enPt = [meta('en'), meta('pt-BR')];
  const four = [meta('en'), meta('pt-BR'), meta('es'), meta('fr')];

  it.each([
    [['pt-BR'], 'pt-BR'],
    [['en'], 'en'],
    [['en-US', 'pt-BR'], 'en'],
    [['pt-BR', 'en-US'], 'pt-BR'],
    [['pt'], 'pt-BR'],
    [['pt-PT'], 'pt-BR'],
    [['ja-JP', 'pt'], 'pt-BR'],
    [['ja-JP', 'ko-KR'], 'en'],
    [['pt_br'], 'pt-BR'],
    [['  PT-br '], 'pt-BR'],
    [[], 'en'],
  ])('resolveLocale(%j) → %s with [en, pt-BR]', (candidates, expected) => {
    expect(resolveLocale(candidates, enPt)).toBe(expected);
  });

  it.each([
    [['es-MX'], 'es'],
    [['fr-CA', 'pt-BR'], 'fr'],
    [['de', 'es'], 'es'],
    [['pt-PT', 'es'], 'pt-BR'],
    [['en-GB', 'fr'], 'en'],
  ])('resolveLocale(%j) → %s with [en, pt-BR, es, fr]', (candidates, expected) => {
    expect(resolveLocale(candidates, four)).toBe(expected);
  });

  it('matchLocale returns null instead of defaulting to en', () => {
    expect(matchLocale(['ja-JP', 'ko'], enPt)).toBeNull();
    expect(matchLocale([''], enPt)).toBeNull();
    expect(matchLocale(['pt'], enPt)).toBe('pt-BR');
  });

  describe('detectInitialLocale', () => {
    afterEach(() => {
      vi.unstubAllGlobals();
    });

    const stub = (saved: string | null, languages: string[], language = '') => {
      vi.stubGlobal('window', {
        localStorage: { getItem: (k: string) => (k === STORAGE_KEY ? saved : null) },
      });
      vi.stubGlobal('navigator', { languages, language });
    };

    it('prefers a supported saved locale over the browser list', () => {
      stub('pt-BR', ['en-US']);
      expect(detectInitialLocale(enPt)).toBe('pt-BR');
    });

    it('ignores an unsupported saved locale', () => {
      stub('xx', ['pt-PT', 'en']);
      expect(detectInitialLocale(enPt)).toBe('pt-BR');
    });

    it('falls back to navigator.language when navigator.languages is empty', () => {
      stub(null, [], 'pt-BR');
      expect(detectInitialLocale(enPt)).toBe('pt-BR');
    });

    it('survives blocked storage', () => {
      vi.stubGlobal('window', {
        localStorage: {
          getItem: () => {
            throw new Error('SecurityError');
          },
        },
      });
      vi.stubGlobal('navigator', { languages: ['ja'], language: 'ja' });
      expect(detectInitialLocale(enPt)).toBe('en');
    });
  });

  it('landingHrefFor maps every locale to an overview path', () => {
    expect(landingHrefFor('en')).toBe('/');
    expect(landingHrefFor('en-US')).toBe('/');
    expect(landingHrefFor('xx')).toBe('/');
    for (const l of SUPPORTED_LOCALES) {
      expect(landingHrefFor(l.code)).toBe(l.landingPath);
    }
  });
});

describe('interpolate', () => {
  it('substitutes known params and keeps unknown ones', () => {
    expect(interpolate('{a} and {b}', { a: 1 })).toBe('1 and {b}');
    expect(interpolate('{count} pp', { count: 0 })).toBe('0 pp');
  });

  it('leaves the template intact without params (literal pattern examples)', () => {
    expect(interpolate('Book {n}')).toBe('Book {n}');
  });
});

describe('formatters', () => {
  it('formats numbers per locale and caches formatters', () => {
    expect(numberFormat('en', 1).format(1234.56)).toBe('1,234.6');
    expect(numberFormat('pt-BR', 1).format(1234.56)).toBe('1.234,6');
    expect(numberFormat('pt-BR', 1)).toBe(numberFormat('pt-BR', 1));
  });

  it('formats dates per locale and caches formatters', () => {
    // Midday UTC keeps the calendar day stable across time zones.
    const d = new Date(Date.UTC(2026, 0, 15, 12, 0));
    expect(dateFormat('en').format(d)).toMatch(/Jan 15, 2026/);
    expect(dateFormat('pt-BR').format(d)).toMatch(/15 de jan\.? de 2026/);
    expect(dateFormat('pt-BR')).toBe(dateFormat('pt-BR'));
  });
});

describe('plurals', () => {
  const ptMessages: LocaleMessages = {
    'images.countSummary.one': '{count} imagem',
    'images.countSummary.other': '{count} imagens',
  };

  it.each([
    [0, '0 images'],
    [1, '1 image'],
    [2, '2 images'],
    [1_000_000, '1000000 images'],
  ])('en: %d → %s', (count, expected) => {
    expect(createTranslator('en', null).tp('images.countSummary', count)).toBe(expected);
  });

  it.each([
    [0, '0 imagens'],
    [1, '1 imagem'],
    [2, '2 imagens'],
    [1_000_000, '1000000 imagens'],
  ])('pt-BR: %d → %s', (count, expected) => {
    expect(createTranslator('pt-BR', ptMessages).tp('images.countSummary', count)).toBe(expected);
  });

  it('maps 0 to other in Portuguese and keeps CLDR elsewhere', () => {
    expect(pluralCategory('pt-BR', 0)).toBe('other');
    expect(pluralCategory('pt', 0)).toBe('other');
    expect(pluralCategory('pt-BR', 1)).toBe('one');
    expect(pluralCategory('en', 0)).toBe('other');
    expect(pluralCategory('en', 1)).toBe('one');
    expect(pluralCategory('fr', 0)).toBe('one');
  });

  it('prefers an explicit .zero form', () => {
    const tr = createTranslator('pt-BR', {
      ...ptMessages,
      ['images.countSummary.zero' as keyof LocaleMessages]: 'nenhuma imagem',
    });
    expect(tr.tp('images.countSummary', 0)).toBe('nenhuma imagem');
    expect(tr.tp('images.countSummary', 3)).toBe('3 imagens');
  });

  it('falls back to English for keys a translation lacks', () => {
    const tr = createTranslator('pt-BR', ptMessages);
    expect(tr.t('common.cancel')).toBe('Cancel');
    expect(tr.tp('status.widows', 2)).toBe('2 widows/orphans');
    expect(tr.t('pageDesign.slotDivider', { title: 'Parte I' })).toBe('Divider · Parte I');
  });
});
