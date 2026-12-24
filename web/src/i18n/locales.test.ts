import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { binderyMarkFor, foldSearch } from '@/features/panels/CommandPalette';
import { formatHistoryAction, HISTORY_ACTION_KEYS } from '@/state/store/editorSlice';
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
const PLURAL_SUFFIX_RE = /\.(?:zero|one|two|few|many|other)$/;
const PLACEHOLDER_RE = /\{([a-zA-Z0-9_]+)\}/g;
const LANDING_SEO_ANCHORS = ['Bookbinder-JS', 'bookbinding js', 'bookbind js'];
const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SKIP_DIRS = new Set([
  path.join(SRC_DIR, 'wasm-pkg'),
  path.join(SRC_DIR, 'i18n', 'locales'),
  path.join(SRC_DIR, 'i18n', 'landing'),
]);
const KEY_LITERAL_RE =
  /'([a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+)'|"([a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+)"|`([a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+)`/g;
const DYNAMIC_KEY_TEMPLATE_RE =
  /`([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_-]+)*\.)\$\{[^}\n]+\}((?:\.[a-zA-Z0-9_-]+)*)`/g;

function walkProductionSources(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(full)) continue;
      out.push(...walkProductionSources(full));
    } else if (
      entry.isFile() &&
      /\.(?:ts|tsx)$/.test(entry.name) &&
      !/\.(?:test|spec)\.(?:ts|tsx)$/.test(entry.name)
    ) {
      out.push(full);
    }
  }
  return out;
}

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
  const firstOutOfOrder = keys.findIndex((k, i) => k !== refKeys[i]);
  expect(
    firstOutOfOrder,
    firstOutOfOrder >= 0
      ? `${name}: key order differs from en at index ${firstOutOfOrder} (got "${keys[firstOutOfOrder]}", expected "${refKeys[firstOutOfOrder]}")`
      : `${name}: key order`,
  ).toBe(-1);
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

  it('references every key in web/src/ (no unused catalog entries)', () => {
    const files = walkProductionSources(SRC_DIR);
    expect(files.length).toBeGreaterThan(0);

    const literals = new Set<string>();
    const templates: Array<{ prefix: string; suffix: string }> = [];
    for (const file of files) {
      const content = readFileSync(file, 'utf8');
      for (const m of content.matchAll(KEY_LITERAL_RE)) {
        literals.add(m[1] ?? m[2] ?? m[3]);
      }
      for (const m of content.matchAll(DYNAMIC_KEY_TEMPLATE_RE)) {
        templates.push({ prefix: m[1], suffix: m[2] });
      }
    }

    const matchesTemplate = (candidate: string) =>
      templates.some(
        ({ prefix, suffix }) =>
          candidate.startsWith(prefix) &&
          candidate.endsWith(suffix) &&
          candidate.length > prefix.length + suffix.length,
      );

    const unused: string[] = [];
    for (const key of Object.keys(en)) {
      const base = PLURAL_SUFFIX_RE.test(key) ? key.replace(PLURAL_SUFFIX_RE, '') : null;
      const used =
        literals.has(key) ||
        (base !== null && literals.has(base)) ||
        matchesTemplate(key) ||
        (base !== null && matchesTemplate(base));
      if (!used) unused.push(key);
    }
    expect(unused, 'Unused keys in web/src/i18n/locales/en.json').toEqual([]);
  });
});

describe('translated Studio catalogs', () => {
  it('scopes the Format Guide import summary to rich manuscript formats', () => {
    for (const [code, raw] of studio) {
      const summary = (raw as Record<string, string>)['canvas.formatGuideSummary'];
      for (const format of ['EPUB', 'Word', 'Markdown', 'HTML']) {
        expect(summary, code).toContain(format);
      }
    }
  });

  it('names front and back matter consistently in the Format Guide and Word export note', () => {
    for (const [code, raw] of studio) {
      const catalog = raw as Record<string, string>;
      const section = code === 'en'
        ? 'front and back matter'
        : catalog['bookOpt.sectionBookPages'].toLocaleLowerCase(code);
      for (const key of [
        'canvas.formatGuideLayoutDetails', 'exportManuscript.bookLayoutReimport',
        'exportManuscript.note.docx', 'exportManuscript.note.docxLayout',
      ]) {
        expect(catalog[key].toLocaleLowerCase(code), `${code} ${key}`).toContain(section);
      }
    }
  });

  it('connects the DOCX option to the Format Guide and explains pagination in every locale', () => {
    const updateMenu: Record<string, string> = {
      en: 'Tools > Update > Indexes and Tables',
      'pt-BR': 'Ferramentas > Atualizar > Índices e sumários',
      es: 'Herramientas > Actualizar > Índices y tablas',
      fr: 'Outils > Actualiser > Index et Tables',
      de: 'Extras > Aktualisieren > Verzeichnisse',
    };
    for (const [code, raw] of studio) {
      const catalog = raw as Record<string, string>;
      const guide = catalog['canvas.formatGuideEditableDetails'];
      expect(guide, code).toContain('{option}');
      expect(guide, code).toContain('Affinity Publisher');
      const note = catalog['exportManuscript.note.docxLayout'];
      for (const name of ['.docx', 'Word', 'LibreOffice', 'PDF', updateMenu[code]]) {
        expect(note, code).toContain(name);
      }
      expect(note, code).not.toContain('Affinity');
      expect(catalog['exportManuscript.note.docx'], code).not.toContain(' > ');
    }
  });

  it('names the paragraph actions in accessible labels, tips, conflicts and guided edits', () => {
    for (const [code, raw] of studio) {
      const catalog = raw as Record<string, string>;
      for (const [button, keys] of [
        ['common.apply', [
          'edit.saveBlockAria', 'edit.saveBlockTip', 'errors.draftConflict',
          'edit.removeMeHint',
        ]],
        ['common.discard', ['edit.discardBlockTip', 'errors.draftConflict']],
      ] as const) {
        for (const key of keys) {
          expect(catalog[key].toLocaleLowerCase(code), `${code} ${key}`).toContain(catalog[button].toLocaleLowerCase(code));
        }
      }
    }
  });

  it('uses Apply and Discard consistently when drafts block another action', () => {
    // Allow imperatives, participles and attached pronouns in the translated instructions.
    const verbs: Record<string, [RegExp, RegExp]> = {
      en: [/appl(y|ied)/i, /discard/i],
      'pt-BR': [/apli(c|qu)/i, /descart/i],
      es: [/apl[ií]c/i, /desc[aá]rt/i],
      fr: [/appliqu/i, /abandonn/i],
      de: [/an(ge)?wend/i, /verwerf/i],
    };
    for (const [code, raw] of studio) {
      const catalog = raw as Record<string, string>;
      for (const key of [
        'toast.undoBlockedByDrafts', 'toast.redoBlockedByDrafts', 'toast.deleteBlockedByDrafts',
        'toast.replaceBlockedByDrafts', 'toast.smartTypographyBlockedByDrafts',
        'structure.saveDraftsFirst', 'edit.formatSwitchDirtyTip',
        'edit.unsavedDraftsExcluded.one', 'edit.unsavedDraftsExcluded.other',
        'replace.browserDrafts', 'close.browserDrafts',
      ]) {
        for (const verb of verbs[code]) expect(catalog[key], `${code} ${key}`).toMatch(verb);
      }
    }
  });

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

  it('matches SUPPORTED_LOCALES one-to-one', () => {
    const supported = SUPPORTED_LOCALES.map((l) => l.code).sort();
    const landingCodes = [...landing.keys()].sort();
    expect(landingCodes).toEqual(supported);
  });

  it('uses non-breaking spaces before French double punctuation (; : ? !)', () => {
    const frStudio = studio.get('fr') as Record<string, string>;
    const frLanding = landing.get('fr') as Record<string, string>;
    for (const [source, catalog] of [
      ['locales/fr.json', frStudio],
      ['landing/fr.json', frLanding],
    ] as const) {
      const bad = Object.entries(catalog)
        .filter(([, value]) => / [;:?!]/.test(value))
        .map(([key]) => key);
      expect(bad, `${source}: plain space before ; : ? !`).toEqual([]);
    }
  });
});

describe('copy guardrails in web/src/', () => {
  // A `unit` prop written as a literal: `unit="mm"`, `unit='pt'`, `unit={'em'}`.
  const HARDCODED_UNIT_RE = /\bunit=(?:["']|\{\s*["'`])(?:mm|pt|em)\b/;
  // The Smart Typography panel shows what its dash rule produces; that em-dash is the feature.
  const SMART_DASH_EXAMPLE = "dashes: '-- → —'";

  const sources = walkProductionSources(SRC_DIR).map((file) => ({
    file: path.relative(SRC_DIR, file),
    lines: readFileSync(file, 'utf8').split('\n'),
  }));
  const offending = (isOffence: (line: string) => boolean) =>
    sources.flatMap(({ file, lines }) =>
      lines.flatMap((line, i) => (isOffence(line) ? [`${file}:${i + 1}`] : [])),
    );

  it('reads every unit label from the catalog, never from a literal `unit` prop', () => {
    expect(sources.length).toBeGreaterThan(0);
    expect(offending((line) => HARDCODED_UNIT_RE.test(line))).toEqual([]);
  });

  it('holds no em-dash in source outside the Smart Typography example', () => {
    expect(
      offending((line) => line.includes('—') && !line.includes(SMART_DASH_EXAMPLE)),
    ).toEqual([]);
  });

  it('holds no em-dash in any catalog', () => {
    const catalogs = [
      ...[...studio.entries()].map(([code, raw]) => [`locales/${code}.json`, flatten(raw)] as const),
      ...[...catalogsByCode(landingModules).entries()].map(
        ([code, raw]) => [`landing/${code}.json`, flatten(raw)] as const,
      ),
    ];
    for (const [name, catalog] of catalogs) {
      const bad = Object.entries(catalog)
        .filter(([, value]) => typeof value === 'string' && value.includes('—'))
        .map(([key]) => key);
      expect(bad, `${name}: em-dash in copy`).toEqual([]);
    }
  });
});

interface GlossaryRule {
  pattern: string;
  match?: 'word' | 'wordRegex' | 'regex';
  caseSensitive?: boolean;
  reason: string;
  allowKeys?: string[];
  allowPhrases?: Record<string, string[]>;
  rejects: string[];
}

interface GlossaryLocalePolicy {
  label: string;
  address: string;
  imperativeStyle: string;
  quotes: string;
  punctuationNotes: string;
  rationale: string;
  registerChecks: GlossaryRule[];
}

interface GlossaryTerm {
  id: string;
  term: string;
  domain: 'bookbinding' | 'imposition' | 'typography' | 'studio';
  partOfSpeech: 'noun' | 'verb' | 'adjective' | 'phrase';
  description: string;
  preferred: Record<string, string[]>;
  forbidden?: Record<string, GlossaryRule[]>;
  notes?: string;
}

interface SemanticGlossary {
  version: number;
  description: string;
  locales: Record<string, GlossaryLocalePolicy>;
  terms: GlossaryTerm[];
}

const VALID_DOMAINS = new Set(['bookbinding', 'imposition', 'typography', 'studio']);
const VALID_POS = new Set(['noun', 'verb', 'adjective', 'phrase']);
const VALID_MATCH_MODES = new Set(['word', 'wordRegex', 'regex']);

function compileGlossaryRule(rule: GlossaryRule): RegExp {
  const flags = rule.caseSensitive ? 'u' : 'iu';
  if (rule.match === 'regex') {
    return new RegExp(rule.pattern, flags);
  }
  if (rule.match === 'wordRegex') {
    return new RegExp(`(?<![\\p{L}\\p{N}])(?:${rule.pattern})(?![\\p{L}\\p{N}])`, flags);
  }
  const escaped = rule.pattern.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return new RegExp(`(?<![\\p{L}\\p{N}])${escaped}(?![\\p{L}\\p{N}])`, flags);
}

function stripGlossaryPlaceholders(value: string): string {
  // Replace `{name}` with `{}` so variable names never trigger rules while preserving
  // word boundaries and post-placeholder units such as `{inchH}"`.
  return value.replace(PLACEHOLDER_RE, '{}');
}

function stripAllowedPhrases(text: string, phrases: readonly string[] | undefined): string {
  if (!phrases || phrases.length === 0) return text;
  let out = text;
  for (const phrase of phrases) {
    out = out.split(phrase).join('{}');
  }
  return out;
}

function scanGlossaryViolations(
  locale: string,
  catalog: Record<string, string>,
  glossary: SemanticGlossary,
): string[] {
  const violations: string[] = [];
  const checkRules = (scope: string, rules: readonly GlossaryRule[]) => {
    for (const rule of rules) {
      const re = compileGlossaryRule(rule);
      const allowed = new Set(rule.allowKeys ?? []);
      for (const [key, value] of Object.entries(catalog)) {
        if (allowed.has(key)) continue;
        const prose = stripAllowedPhrases(
          stripGlossaryPlaceholders(value),
          rule.allowPhrases?.[key],
        );
        if (re.test(prose)) {
          violations.push(`${key} [${scope}]: matched "${rule.pattern}" (${rule.reason})`);
        }
      }
    }
  };
  checkRules('register', glossary.locales[locale]?.registerChecks ?? []);
  for (const term of glossary.terms) {
    checkRules(term.id, term.forbidden?.[locale] ?? []);
  }
  return violations;
}

describe('semantic bookbinding & typography glossary', () => {
  const rawGlossary = readFileSync(new URL('./glossary.json', import.meta.url), 'utf8');
  const glossary = JSON.parse(rawGlossary) as SemanticGlossary;
  const supportedCodes = SUPPORTED_LOCALES.map((l) => l.code).sort();
  const landingCatalogs = catalogsByCode(landingModules);

  it('has a valid schema covering every supported locale without em-dashes', () => {
    expect(glossary.version).toBe(1);
    expect(glossary.description.trim().length).toBeGreaterThan(0);
    expect(rawGlossary).not.toContain('—');
    expect(Object.keys(glossary.locales).sort()).toEqual(supportedCodes);

    const validateRule = (label: string, rule: GlossaryRule) => {
      expect(rule.pattern.trim(), `${label}.pattern`).not.toBe('');
      expect(rule.reason.trim(), `${label}.reason`).not.toBe('');
      if (rule.match !== undefined) {
        expect(VALID_MATCH_MODES.has(rule.match), `${label}.match`).toBe(true);
      }
      expect(Array.isArray(rule.rejects) && rule.rejects.length > 0, `${label}.rejects`).toBe(true);
      const re = compileGlossaryRule(rule);
      for (const sample of rule.rejects) {
        expect(re.test(stripGlossaryPlaceholders(sample)), `${label} must reject "${sample}"`).toBe(
          true,
        );
      }
    };

    for (const code of supportedCodes) {
      const policy = glossary.locales[code];
      expect(policy.label.trim(), `${code}.label`).not.toBe('');
      expect(policy.address.trim(), `${code}.address`).not.toBe('');
      expect(policy.imperativeStyle.trim(), `${code}.imperativeStyle`).not.toBe('');
      expect(policy.quotes.trim(), `${code}.quotes`).not.toBe('');
      expect(policy.rationale.trim(), `${code}.rationale`).not.toBe('');
      expect(Array.isArray(policy.registerChecks), `${code}.registerChecks`).toBe(true);
      for (const rule of policy.registerChecks) {
        validateRule(`${code}.registerChecks(${rule.pattern})`, rule);
      }
    }

    expect(glossary.terms.length).toBeGreaterThanOrEqual(60);
    const seenIds = new Set<string>();
    for (const term of glossary.terms) {
      expect(seenIds.has(term.id), `duplicate glossary id "${term.id}"`).toBe(false);
      seenIds.add(term.id);
      expect(term.term.trim(), `${term.id}.term`).not.toBe('');
      expect(VALID_DOMAINS.has(term.domain), `${term.id}.domain`).toBe(true);
      expect(VALID_POS.has(term.partOfSpeech), `${term.id}.partOfSpeech`).toBe(true);
      expect(term.description.trim(), `${term.id}.description`).not.toBe('');
      expect(Object.keys(term.preferred).sort(), `${term.id}.preferred locales`).toEqual(supportedCodes);
      for (const code of supportedCodes) {
        expect(term.preferred[code].length, `${term.id}.preferred.${code}`).toBeGreaterThan(0);
        for (const pref of term.preferred[code]) {
          expect(pref.trim(), `${term.id}.preferred.${code} non-empty`).not.toBe('');
        }
      }
      if (term.forbidden) {
        for (const [code, rules] of Object.entries(term.forbidden)) {
          expect(supportedCodes, `${term.id}.forbidden locale "${code}"`).toContain(code);
          for (const rule of rules) {
            validateRule(`${term.id}.forbidden.${code}(${rule.pattern})`, rule);
          }
        }
      }
    }
  });

  it('keeps every glossary preferred concept anchored in live catalogs', () => {
    const ungrounded: string[] = [];
    for (const code of supportedCodes) {
      const studioCat = studio.get(code) as Record<string, string>;
      const landingCat = flatten(landingCatalogs.get(code)) as Record<string, string>;
      const corpus = [...Object.values(studioCat), ...Object.values(landingCat)].join('\n');
      for (const term of glossary.terms) {
        const hit = term.preferred[code].some((pref) => {
          const escaped = pref.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
          return new RegExp(`(?<![\\p{L}\\p{N}])${escaped}(?![\\p{L}\\p{N}])`, 'iu').test(corpus);
        });
        if (!hit) {
          ungrounded.push(`${code}:${term.id} (${term.preferred[code].join(', ')})`);
        }
      }
    }
    expect(ungrounded).toEqual([]);
  });

  it('keeps every glossary allowKeys and allowPhrases entry live and necessary (no dead allowlists)', () => {
    const stale: string[] = [];
    for (const code of supportedCodes) {
      const studioCat = studio.get(code) as Record<string, string>;
      const landingCat = flatten(landingCatalogs.get(code)) as Record<string, string>;
      const allRules: Array<[string, GlossaryRule]> = [
        ...glossary.locales[code].registerChecks.map((r): [string, GlossaryRule] => ['register', r]),
        ...glossary.terms.flatMap((t) =>
          (t.forbidden?.[code] ?? []).map((r): [string, GlossaryRule] => [t.id, r]),
        ),
      ];
      for (const [scope, rule] of allRules) {
        const re = compileGlossaryRule(rule);
        for (const key of rule.allowKeys ?? []) {
          const text = studioCat[key] ?? landingCat[key];
          if (typeof text !== 'string') {
            stale.push(`${code}:${scope}:${key} (key does not exist)`);
          } else if (!re.test(stripGlossaryPlaceholders(text))) {
            stale.push(`${code}:${scope}:${key} (text no longer matches "${rule.pattern}")`);
          }
        }
        for (const [key, phrases] of Object.entries(rule.allowPhrases ?? {})) {
          const text = studioCat[key] ?? landingCat[key];
          if (typeof text !== 'string') {
            stale.push(`${code}:${scope}:${key} (allowPhrases key does not exist)`);
            continue;
          }
          const prose = stripGlossaryPlaceholders(text);
          if (!re.test(prose)) {
            stale.push(`${code}:${scope}:${key} (allowPhrases key no longer matches "${rule.pattern}")`);
            continue;
          }
          for (const phrase of phrases) {
            if (!prose.includes(phrase)) {
              stale.push(`${code}:${scope}:${key} (allowPhrase "${phrase}" not found in text)`);
            } else if (!re.test(stripGlossaryPlaceholders(phrase))) {
              stale.push(`${code}:${scope}:${key} (allowPhrase "${phrase}" does not match "${rule.pattern}")`);
            }
          }
        }
      }
    }
    expect(stale).toEqual([]);
  });

  for (const code of supportedCodes) {
    it(`locales/${code}.json and landing/${code}.json obey the semantic glossary and register policy`, () => {
      const studioCat = studio.get(code) as Record<string, string>;
      const landingCat = flatten(landingCatalogs.get(code)) as Record<string, string>;
      expect(
        scanGlossaryViolations(code, studioCat, glossary),
        `locales/${code}.json glossary/register violations`,
      ).toEqual([]);
      expect(
        scanGlossaryViolations(code, landingCat, glossary),
        `landing/${code}.json glossary/register violations`,
      ).toEqual([]);
    });
  }

  it('catches register clashes, phrase-level leaks, and false friends (ratchet is non-vacuous)', () => {
    expect(scanGlossaryViolations('de', { k: 'Wählen Sie eine Datei für Ihr Buch.' }, glossary)).not.toEqual([]);
    // Phrase-level allowlist must still catch a formal Sie added elsewhere in the same string.
    expect(
      scanGlossaryViolations(
        'de',
        {
          'warn.monospaceFontMissingGlyphsGeneric.other':
            'Sie können in einer anderen Schrift erscheinen. Prüfen Sie die Datei.',
        },
        glossary,
      ),
    ).not.toEqual([]);
    expect(scanGlossaryViolations('de', { k: 'Die Verdrängung verschiebt Druckbögen einer Signatur.' }, glossary).length).toBeGreaterThanOrEqual(3);
    expect(scanGlossaryViolations('fr', { k: 'Choisis une police et vérifie « test ».' }, glossary).length).toBeGreaterThanOrEqual(2);
    expect(scanGlossaryViolations('fr', { k: 'Activer le sommaire et la collation.' }, glossary).length).toBeGreaterThanOrEqual(2);
    expect(scanGlossaryViolations('es', { k: 'Use otra fuente para el desmedro en vista de Pliegos.' }, glossary).length).toBeGreaterThanOrEqual(3);
    expect(scanGlossaryViolations('pt-BR', { k: 'Veja a pré-visualização da assinatura na goteira.' }, glossary).length).toBeGreaterThanOrEqual(3);
    expect(scanGlossaryViolations('en', { k: 'Load more nodes' }, glossary)).not.toEqual([]);
  });
});

describe('CommandPalette foldSearch', () => {
  it('folds diacritics, German ß, and French œ case-insensitively', () => {
    expect(foldSearch('Configurações')).toBe('configuracoes');
    expect(foldSearch('Estantería')).toBe('estanteria');
    expect(foldSearch('Paramètres')).toBe('parametres');
    expect(foldSearch('Grouper nœuds')).toBe('grouper noeuds');
    expect(foldSearch('Ausschießen')).toBe('ausschiessen');
    expect(foldSearch('Satzprüfer & Stände')).toBe('satzprufer & stande');
  });
});

describe('CommandPalette bindery marks search', () => {
  const terms = (query: string) => foldSearch(query).split(/\s+/).filter(Boolean);
  const unaccented = (s: string) => s.normalize('NFD').replace(/[\u0300-\u036f]/g, '');

  it.each(SUPPORTED_LOCALES.map((l) => l.code))(
    'aims at the collation switch by its label or plain name, with and without accents, in %s',
    (code) => {
      const cat = studio.get(code) as Record<string, string>;
      const names = {
        fold: [cat['impose.foldMarks']],
        trim: [cat['impose.trimMarks']],
        collation: [cat['impose.collationMarks'], cat['impose.collationMarksPlain']],
      };
      for (const query of [cat['impose.collationMarks'], cat['impose.collationMarksPlain'], 'collation marks']) {
        expect(binderyMarkFor(terms(query), names), query).toBe('collation');
        expect(binderyMarkFor(terms(unaccented(query)), names), unaccented(query)).toBe('collation');
      }
      expect(binderyMarkFor(terms(cat['impose.foldMarks']), names)).toBe('fold');
      expect(binderyMarkFor(terms(cat['impose.trimMarks']), names)).toBe('trim');
    },
  );
});

describe('locale resolution', () => {
  const meta = (code: string): LocaleMeta => ({ code, label: code, dir: 'ltr', landingPath: '/' });
  const enPt = [meta('en'), meta('pt-BR')];
  const allFive = [meta('en'), meta('pt-BR'), meta('es'), meta('fr'), meta('de')];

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
    [['es-ES'], 'es'],
    [['fr-CA', 'pt-BR'], 'fr'],
    [['fr-FR'], 'fr'],
    [['de-DE'], 'de'],
    [['de-AT', 'es'], 'de'],
    [['de-CH'], 'de'],
    [['ja-JP', 'de-DE'], 'de'],
    [['pt-PT', 'es'], 'pt-BR'],
    [['en-GB', 'fr'], 'en'],
    [['ja-JP', 'ko-KR'], 'en'],
  ])('resolveLocale(%j) → %s with [en, pt-BR, es, fr, de]', (candidates, expected) => {
    expect(resolveLocale(candidates, allFive)).toBe(expected);
    expect(resolveLocale(candidates, SUPPORTED_LOCALES)).toBe(expected);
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
    expect(numberFormat('es', 1).format(12345.56)).toBe('12.345,6');
    expect(numberFormat('fr', 1).format(1234.56)).toMatch(/^1[\s\u00a0\u202f]234,6$/);
    expect(numberFormat('de', 1).format(1234.56)).toBe('1.234,6');
    expect(numberFormat('en', 2, 2).format(0.2)).toBe('0.20');
    expect(numberFormat('pt-BR', 2, 2).format(0.2)).toBe('0,20');
    expect(numberFormat('de', 2, 2).format(1)).toBe('1,00');
    expect(numberFormat('fr', 3, 3).format(0.05)).toBe('0,050');
    expect(numberFormat('es', 1, 1).format(100)).toBe('100,0');
    for (const code of ['pt-BR', 'es', 'fr', 'de']) {
      expect(numberFormat(code, 1)).toBe(numberFormat(code, 1));
      expect(numberFormat(code, 2, 2)).toBe(numberFormat(code, 2, 2));
    }
  });

  it('formats dates per locale and caches formatters', () => {
    // Midday UTC keeps the calendar day stable across time zones.
    const d = new Date(Date.UTC(2026, 0, 15, 12, 0));
    expect(dateFormat('en').format(d)).toMatch(/Jan 15, 2026/);
    expect(dateFormat('pt-BR').format(d)).toMatch(/15 de jan\.? de 2026/);
    expect(dateFormat('es').format(d)).toMatch(/15 ene\.? 2026/);
    expect(dateFormat('fr').format(d)).toMatch(/15 janv\.? 2026/);
    expect(dateFormat('de').format(d)).toMatch(/15\.01\.2026/);
    for (const code of ['pt-BR', 'es', 'fr', 'de']) {
      expect(dateFormat(code)).toBe(dateFormat(code));
    }
  });
});

describe('plurals', () => {
  const ptMessages: LocaleMessages = {
    'images.countSummary.one': '{count} imagem',
    'images.countSummary.other': '{count} imagens',
  };
  const esMessages = studio.get('es') as LocaleMessages;
  const frMessages = studio.get('fr') as LocaleMessages;
  const deMessages = studio.get('de') as LocaleMessages;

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

  it.each([
    [0, '0 imágenes'],
    [1, '1 imagen'],
    [2, '2 imágenes'],
    [1_000_000, '1000000 imágenes'],
  ])('es: %d → %s', (count, expected) => {
    expect(createTranslator('es', esMessages).tp('images.countSummary', count)).toBe(expected);
  });

  it.each([
    [0, '0 feuille'],
    [1, '1 feuille'],
    [2, '2 feuilles'],
    [1_000_000, '1000000 feuilles'],
  ])('fr: %d → %s (0 uses singular in French)', (count, expected) => {
    expect(createTranslator('fr', frMessages).tp('impose.preview.sheetCount', count)).toBe(expected);
  });

  it.each([
    [0, '0 Bilder'],
    [1, '1 Bild'],
    [2, '2 Bilder'],
    [1_000_000, '1000000 Bilder'],
  ])('de: %d → %s', (count, expected) => {
    expect(createTranslator('de', deMessages).tp('images.countSummary', count)).toBe(expected);
  });

  it('maps 0 to other in Portuguese and keeps CLDR elsewhere', () => {
    expect(pluralCategory('pt-BR', 0)).toBe('other');
    expect(pluralCategory('pt', 0)).toBe('other');
    expect(pluralCategory('pt-BR', 1)).toBe('one');
    expect(pluralCategory('en', 0)).toBe('other');
    expect(pluralCategory('en', 1)).toBe('one');
    expect(pluralCategory('es', 0)).toBe('other');
    expect(pluralCategory('es', 1)).toBe('one');
    expect(pluralCategory('fr', 0)).toBe('one');
    expect(pluralCategory('fr', 1)).toBe('one');
    expect(pluralCategory('fr', 2)).toBe('other');
    expect(pluralCategory('de', 0)).toBe('other');
    expect(pluralCategory('de', 1)).toBe('one');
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

  it('localizes every undo/redo history action in all 5 locales without leaking raw engine names', () => {
    const actions = Object.keys(HISTORY_ACTION_KEYS);
    expect(actions.length).toBeGreaterThanOrEqual(16);
    for (const [code, raw] of studio.entries()) {
      const tr = createTranslator(code, code === 'en' ? null : (raw as LocaleMessages));
      for (const action of actions) {
        const label = formatHistoryAction(action, tr.t);
        expect(label, `${code}: ${action}`).not.toBe('');
        expect(label, `${code}: ${action} must not leak underscores`).not.toContain('_');
        expect(label, `${code}: ${action} must not leak raw engine string`).not.toBe(
          action.replace(/_/g, ' '),
        );
      }
      expect(formatHistoryAction('future_unknown_action', tr.t)).toBe('future unknown action');
    }
  });
});
