import type { MessageKey } from '@/i18n';
import type { ConceptKey, StepId, TutorialStep } from './steps';

export type LocaleCode = 'en' | 'de' | 'pt-BR' | 'es' | 'fr';

export type LedgerIssue =
  | { kind: 'forwardReference'; step: StepId; concept: ConceptKey }
  | { kind: 'taughtTwice'; step: StepId; concept: ConceptKey };

export type MentionIssue = {
  kind: 'forwardMention';
  /** The step whose text names the concept too early; `finish` for the closing card. */
  step: StepId | 'finish';
  concept: ConceptKey;
  locale: LocaleCode;
  key: string;
};

export type LocaleMessageMap = Readonly<Record<string, string>>;

/** A word-bounded, case-insensitive match; spaces in `alternatives` match any whitespace run. */
function word(alternatives: string): RegExp {
  const body = alternatives.replace(/ /g, '\\s+');
  return new RegExp(`(?<![\\p{L}\\p{N}])(?:${body})(?![\\p{L}\\p{N}])`, 'iu');
}

/**
 * The words a learner reads for each concept, per locale, inflections included. Boundaries use
 * Unicode letters, so a word inside a longer word ("folhear" for "folha") never matches. A step may
 * name a concept it teaches, so these only need to catch the concept, not tell teaching from use.
 * German "setzen" stands for compile (the studio's "Buch setzen"); it is safe because no step
 * before the typeset step uses the verb.
 */
export const CONCEPT_LEXICON: Record<ConceptKey, Record<LocaleCode, RegExp>> = {
  spread: {
    en: word('spreads?'),
    de: word('Doppelseiten?'),
    'pt-BR': word('duplas?'),
    es: word('dobles?'),
    fr: word('doubles?'),
  },
  text_view: {
    en: word('text'),
    de: word('Text\\p{L}*'),
    'pt-BR': word('textos?'),
    es: word('textos?'),
    fr: word('textes?'),
  },
  paragraph_edit: {
    en: word('paragraphs?'),
    de: word('Absatz|Absätze|Absätzen|Absatzes'),
    'pt-BR': word('parágrafos?'),
    es: word('párrafos?'),
    fr: word('paragraphes?'),
  },
  ribbon_tab: {
    en: word('ribbon|tabs?'),
    de: word('Leiste|Tabs?|Reiter'),
    'pt-BR': word('faixa|abas?'),
    es: word('cinta|pestañas?'),
    fr: word('ruban|onglets?'),
  },
  smart_typography: {
    en: word('smart typography'),
    de: word('(?:Fein)?typografie'),
    'pt-BR': word('tipografia inteligente'),
    es: word('tipografía inteligente'),
    fr: word('typographie fine'),
  },
  book_options: {
    en: word('book options'),
    de: word('Buchoptionen'),
    'pt-BR': word('opções do livro'),
    es: word('opciones del libro'),
    fr: word('options du livre'),
  },
  running_head: {
    en: word('running heads?|headers?'),
    de: word('Kolumnentitel'),
    'pt-BR': word('cabeçalhos?'),
    es: word('cornisas?'),
    fr: word('titres? courants?'),
  },
  compile: {
    en: word('compil\\p{L}*'),
    de: word('Buch setzen|gesetzte[nrms]?|setzen'),
    'pt-BR': word('compil\\p{L}*'),
    es: word('compil\\p{L}*'),
    fr: word('compil\\p{L}*'),
  },
  craft_inspector: {
    en: word('craft inspector'),
    de: word('Satzprüfer'),
    'pt-BR': word('inspetor de acabamento'),
    es: word('inspector de acabado'),
    fr: word('inspecteur éditorial'),
  },
  short_trailing_page: {
    en: word('(?:short )?trailing pages?|short ends?'),
    de: word('kurz\\p{L}* Ende\\p{L}*'),
    'pt-BR': word('fina(?:l|is) curtas?'),
    es: word('fina(?:l|les) cort[oa]s?'),
    fr: word('fins? courtes?'),
  },
  tighten_spacing: {
    en: word('tighten\\p{L}*'),
    de: word('verdicht\\p{L}*'),
    'pt-BR': word('apert\\p{L}*'),
    es: word('apret\\p{L}*|apriet\\p{L}*'),
    fr: word('resserr\\p{L}*'),
  },
  widows_orphans: {
    en: word('widows?|orphans?'),
    de: word('Hurenkind\\p{L}*|Schusterjung\\p{L}*'),
    'pt-BR': word('viúvas?|órfãs?|órfãos?'),
    es: word('viudas?|huérfan[ao]s?'),
    fr: word('veuves?|orphelines?'),
  },
  signature: {
    en: word('signatures?|sheets?|folds?|folded|folding|sewn'),
    de: word('Lagen?|\\p{L}*bogen\\p{L}*|Falz\\p{L}*|gefalzt\\p{L}*|falzen'),
    'pt-BR': word('cadernos?|folhas?|dobras?|dobrad[oa]s?|costurad[oa]s?'),
    es: word('cuadernillos?|pliegos?|pliegues?|doblad[oa]s?|cosid[oa]s?|plegado'),
    fr: word('cahiers?|feuilles?|plis?|pliées?|pliage|cousues?'),
  },
  sewing_marks: {
    en: word('sewing'),
    de: word('Heftstich\\p{L}*|Heftung|geheftet'),
    'pt-BR': word('costura'),
    es: word('costura'),
    fr: word('couture'),
  },
  imposition: {
    en: word('impos(?:e|es|ed|ing|ition)|printer sheets?'),
    de: word('aus(?:schieß|geschoss)\\p{L}*|Druckbogen'),
    'pt-BR': word('impor|imposi\\p{L}*|impost\\p{L}*'),
    es: word('imponer|imposici\\p{L}*|impuest[oa]s?'),
    fr: word('impos\\p{L}*'),
  },
  export_notes: {
    en: word('notes?'),
    de: word('Hinweis\\p{L}*'),
    'pt-BR': word('observaç\\p{L}*'),
    es: word('notas?'),
    fr: word('points? ouverts?'),
  },
  search: {
    en: word('search\\p{L}*'),
    de: word('Such\\p{L}*'),
    'pt-BR': word('busca\\p{L}*'),
    es: word('búsquedas?|busca\\p{L}*'),
    fr: word('recherches?'),
  },
};

/** Walks the steps in order: every `requires` must be taught earlier, and no concept twice. */
export function validateLedger(
  steps: readonly Pick<TutorialStep, 'id' | 'teaches' | 'requires'>[],
): LedgerIssue[] {
  const issues: LedgerIssue[] = [];
  const taught = new Set<ConceptKey>();
  for (const step of steps) {
    for (const concept of step.requires) {
      if (!taught.has(concept)) issues.push({ kind: 'forwardReference', step: step.id, concept });
    }
    for (const concept of step.teaches) {
      if (taught.has(concept)) issues.push({ kind: 'taughtTwice', step: step.id, concept });
      taught.add(concept);
    }
  }
  return issues;
}

function plain(text: string): string {
  return text.replace(/\*\*/g, '');
}

function message(messages: LocaleMessageMap, key: string): string {
  const text = messages[key];
  if (text === undefined) throw new Error(`Missing message "${key}"`);
  return text;
}

/** A row label with its `{placeholders}` filled from the studio's own labels in that locale. */
function rowLabel(
  row: TutorialStep['rows'][number],
  messages: LocaleMessageMap,
): { key: MessageKey; text: string } {
  let text = message(messages, row.label);
  for (const [name, key] of Object.entries(row.labelParams ?? {})) {
    text = text.split(`{${name}}`).join(message(messages, key));
  }
  return { key: row.label, text };
}

const FINISH_KEYS = ['tutorial.finish.title', 'tutorial.finish.done', 'tutorial.finish.importFile'];

/**
 * Names no concept before the step that teaches it, in any locale. A step may name its own
 * concepts. Scans each step's title, body, task and row labels. The finish card counts as after
 * every step, so it may name any concept the steps teach and nothing they do not.
 */
export function scanMentions(
  steps: readonly TutorialStep[],
  messagesByLocale: Readonly<Record<LocaleCode, LocaleMessageMap>>,
  lexicon: Readonly<Record<ConceptKey, Record<LocaleCode, RegExp>>> = CONCEPT_LEXICON,
): MentionIssue[] {
  const taughtAt = new Map<ConceptKey, number>();
  steps.forEach((step, i) => {
    for (const concept of step.teaches) if (!taughtAt.has(concept)) taughtAt.set(concept, i);
  });
  const concepts = Object.keys(lexicon) as ConceptKey[];
  const issues: MentionIssue[] = [];

  for (const locale of Object.keys(messagesByLocale) as LocaleCode[]) {
    const messages = messagesByLocale[locale];
    const scan = (index: number, step: StepId | 'finish', texts: { key: string; text: string }[]) => {
      for (const { key, text } of texts) {
        for (const concept of concepts) {
          const at = taughtAt.get(concept);
          if (at !== undefined && at <= index) continue;
          if (lexicon[concept][locale].test(plain(text))) {
            issues.push({ kind: 'forwardMention', step, concept, locale, key });
          }
        }
      }
    };
    steps.forEach((step, i) => {
      scan(i, step.id, [
        ...[step.title, step.body, ...(step.bodyTouch ? [step.bodyTouch] : []), step.task].map((key) => ({
          key,
          text: message(messages, key),
        })),
        ...step.rows.map((row) => rowLabel(row, messages)),
      ]);
    });
    scan(
      steps.length,
      'finish',
      FINISH_KEYS.map((key) => ({ key, text: message(messages, key) })),
    );
  }
  return issues;
}
