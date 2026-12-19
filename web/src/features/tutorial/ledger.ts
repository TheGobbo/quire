import type { BookDiagnostics, StructureReport, VolumeSettingsView } from '@/client/types';
import type { MessageKey } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import {
  type ConceptKey, type ParagraphPhase, type RingEnv, type Say, type StepId, type TutorialSlice, type TutorialStep,
  tutorialSlice,
} from './steps';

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
    en: word('(?:compil|typeset)\\p{L}*'),
    de: word('Buch setzen|gesetzte[nrms]?|setzen'),
    'pt-BR': word('(?:compil|diagram)\\p{L}*'),
    es: word('(?:compil|maquet)\\p{L}*'),
    fr: word('(?:compil|compos)\\p{L}*'),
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
    de: word('Heftmarke\\p{L}*|Heftstich\\p{L}*|Heftung|geheftet'),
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

function message(messages: LocaleMessageMap, key: string): string {
  const text = messages[key];
  if (text === undefined) throw new Error(`Missing message "${key}"`);
  return text;
}

const PHASES: readonly ParagraphPhase[] = ['open', 'chapter', 'remove', 'wrong', 'save', 'saving', 'saved', 'undo', 'lost'];
const ENVS: readonly RingEnv[] = [false, true].flatMap((phone) => [false, true].flatMap((touch) =>
  [false, true].flatMap((marker) => [undefined, ...PHASES].map((practice) => ({ phone, touch, marker, practice })))));

/** The store as a fresh Studio holds it, so fields a probe never sets keep their real defaults. */
export function freshStudioSlice(): TutorialSlice {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: () => {},
  });
  const fresh = tutorialSlice(handle.store.getState());
  handle.dispose();
  return fresh;
}

/** Studio states that reach every instruction a row has: views, dialogs, tabs, Inspector and book states. */
export function studioProbes(): TutorialSlice[] {
  const fresh = freshStudioSlice();
  const structure = { volumes: [{ first_node: 1 }], tree: [] } as unknown as StructureReport;
  const diagnostics = {
    widows_and_orphans: [{ page: 3, kind: 'widow' }],
    short_trailing_pages: [{ node_id: 2, page: 5 }],
    total_pages: 10,
  } as unknown as BookDiagnostics;
  const settings = (guard: boolean) => ({
    layout: { widow_orphan_control: guard, page_number_position: 'bottom_center' },
    imposition: { sewing_marks: { mode: 'none' } },
  }) as unknown as VolumeSettingsView;
  const out: TutorialSlice[] = [];
  for (const view of [{ canvasView: 'spread' }, { canvasView: 'edit' }, { canvasView: 'edit', rightToolPanel: 'smart' }] as const) {
    for (const activeModal of [null, { kind: 'bookOptions' }, { kind: 'imposeOptions' }] as const) {
      for (const ribbonTab of ['manuscript', 'design', 'print'] as const) {
        for (const inspector of [
          { inspectorOpen: false, inspectorOpenSections: [] },
          { inspectorOpen: true, inspectorOpenSections: [] },
          { inspectorOpen: true, inspectorOpenSections: ['widows', 'trailing'] },
        ]) {
          for (const shown of [null, diagnostics]) {
            for (const guard of [false, true]) {
              for (const exportPreflight of [null, { kind: 'reading' }] as const) {
                out.push({
                  ...fresh, ...view, ...inspector, activeModal, ribbonTab, ribbonSheetOpen: true, structure,
                  diagnostics: shown, volumeSettings: settings(guard), exportPreflight,
                } as unknown as TutorialSlice);
              }
            }
          }
        }
      }
    }
  }
  return out;
}

/**
 * Every sentence a row can say in the studio states `probes`, on any device: each cue's own,
 * the one it says once the ring finds its control, and what a screen reader hears instead.
 */
export function rowSays(row: TutorialStep['rows'][number], probes: readonly TutorialSlice[]): Say[] {
  const says = new Map<string, Say>();
  for (const s of probes) {
    for (const env of ENVS) {
      for (const cue of row.cues(s, env)) {
        const { spoken, ...say } = cue.say;
        const all = [cue.say, ...(cue.named ? [{ ...say, key: cue.named }] : []), ...(spoken ? [{ ...say, key: spoken }] : [])];
        for (const each of all) says.set(JSON.stringify(each), each);
      }
    }
  }
  return [...says.values()];
}

/**
 * Every instruction a row can show in the studio states `probes`, with its `{placeholders}`
 * filled from the studio's own labels in that locale. The ringed control's own label is never
 * known here, so a cue that reads it is scanned with its catalog name.
 */
export function rowTexts(
  row: TutorialStep['rows'][number],
  messages: LocaleMessageMap,
  probes: readonly TutorialSlice[],
): { key: MessageKey; text: string }[] {
  return rowSays(row, probes).map(({ key, params }) => {
    let text = message(messages, key);
    for (const [name, param] of Object.entries(params ?? {})) {
      text = text.split(`{${name}}`).join(message(messages, param));
    }
    return { key, text };
  });
}

const FINISH_KEYS = ['tutorial.finish.title', 'tutorial.finish.shelf', 'tutorial.finish.explore', 'tutorial.finish.pdf'];

/**
 * Names no concept before the step that teaches it, in any locale. A step may name its own
 * concepts. Scans each step's title, body and row instructions. The finish card counts as after
 * every step, so it may name any concept the steps teach and nothing they do not.
 */
export function scanMentions(
  steps: readonly TutorialStep[],
  messagesByLocale: Readonly<Record<LocaleCode, LocaleMessageMap>>,
  probes: readonly TutorialSlice[],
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
          if (lexicon[concept][locale].test(text)) {
            issues.push({ kind: 'forwardMention', step, concept, locale, key });
          }
        }
      }
    };
    steps.forEach((step, i) => {
      scan(i, step.id, [
        ...[step.title, step.body, ...(step.bodyTouch ? [step.bodyTouch] : [])].map((key) => ({
          key,
          text: message(messages, key),
        })),
        ...step.rows.flatMap((row) => rowTexts(row, messages, probes)),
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
