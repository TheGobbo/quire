import { describe, expect, it } from 'vitest';
import {
  CONCEPT_LEXICON,
  type LocaleCode,
  type LocaleMessageMap,
  rowTexts,
  scanMentions,
  studioProbes,
  validateLedger,
} from './ledger';
import { STEPS } from './steps';

type JsonModule = { default: LocaleMessageMap };

const modules = import.meta.glob<JsonModule>('../../i18n/locales/*.json', { eager: true });
const MESSAGES = Object.fromEntries(
  Object.entries(modules).map(([path, mod]) => [
    path.replace(/^.*\//, '').replace(/\.json$/, ''),
    mod.default,
  ]),
) as Record<LocaleCode, LocaleMessageMap>;
const LOCALES = Object.keys(MESSAGES) as LocaleCode[];

const PROBES = studioProbes();

describe('tutorial concept ledger', () => {
  it('loads all five catalogs', () => {
    expect([...LOCALES].sort()).toEqual(['de', 'en', 'es', 'fr', 'pt-BR']);
  });

  it('teaches every required concept before a step needs it, and each concept once', () => {
    expect(validateLedger(STEPS)).toEqual([]);
  });

  it('names no concept before its step, in any locale (title, body, instructions, finish)', () => {
    expect(scanMentions(STEPS, MESSAGES, PROBES, CONCEPT_LEXICON)).toEqual([]);
  });

  it('teaches each concept in the heading, cue or actions on every device and in every locale', () => {
    const missing: string[] = [];
    for (const locale of LOCALES) {
      for (const step of STEPS) {
        for (const key of [step.body, ...(step.bodyTouch ? [step.bodyTouch] : [])]) {
          const messages = MESSAGES[locale];
          const copy = [
            messages[step.title],
            messages[key],
            ...step.rows.flatMap((row) => rowTexts(row, messages, PROBES).map(({ text }) => text)),
          ].join(' ');
          for (const concept of step.teaches) {
            if (!CONCEPT_LEXICON[concept][locale].test(copy)) {
              missing.push(`${locale}:${key}:${concept}`);
            }
          }
        }
      }
    }
    expect(missing).toEqual([]);
  });

  it('keeps learner copy free of studio jargon the tutorial never teaches', () => {
    const jargon = /\b(?:dpi|duplex|creep|spine|kettle|toc)\b|—/i;
    const hits: string[] = [];
    for (const locale of LOCALES) {
      for (const [key, text] of Object.entries(MESSAGES[locale])) {
        if (key.startsWith('tutorial.') && jargon.test(text)) hits.push(`${locale}:${key}`);
      }
    }
    expect(hits).toEqual([]);
  });

  it('reports a forward reference when impose and export swap places (the gate is not vacuous)', () => {
    const swapped = [...STEPS];
    const sheets = swapped.findIndex((s) => s.id === 'impose');
    const download = swapped.findIndex((s) => s.id === 'export');
    [swapped[sheets], swapped[download]] = [swapped[download], swapped[sheets]];
    expect(validateLedger(swapped)).toContainEqual({
      kind: 'forwardReference',
      step: 'export',
      concept: 'imposition',
    });
  });

  it('reports a concept taught twice', () => {
    const repeated = [STEPS[0], { ...STEPS[1], teaches: [...STEPS[1].teaches, 'spread' as const] }];
    expect(validateLedger(repeated)).toContainEqual({
      kind: 'taughtTwice',
      step: 'edit',
      concept: 'spread',
    });
  });

  it('reports a forward mention when the impose body moves into the first step (the scan is not vacuous)', () => {
    const impose = STEPS.find((s) => s.id === 'impose');
    if (!impose) throw new Error('impose step missing');
    const moved = [{ ...STEPS[0], body: impose.body }, ...STEPS.slice(1)];
    const issues = scanMentions(moved, MESSAGES, PROBES, CONCEPT_LEXICON);
    for (const locale of LOCALES) {
      expect(issues).toContainEqual({
        kind: 'forwardMention',
        step: 'spreads',
        concept: 'imposition',
        locale,
        key: impose.body,
      });
    }
  });

  it('resolves instruction placeholders from the studio labels before scanning', () => {
    const early = STEPS.map((s) =>
      s.id === 'spreads'
        ? { ...s, rows: [...s.rows, STEPS.find((x) => x.id === 'impose')!.rows[1]] }
        : s,
    );
    const issues = scanMentions(early, MESSAGES, PROBES, CONCEPT_LEXICON);
    expect(issues).toContainEqual(
      expect.objectContaining({ step: 'spreads', concept: 'sewing_marks', locale: 'de' }),
    );
  });
});
