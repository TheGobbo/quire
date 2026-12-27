/**
 * Two-line ribbon command label typography (soft hyphens at German compound seams, non-breaking
 * spaces for short function words, line breaks chosen per label). Locale catalogs remain plain
 * text so tooltips, aria-labels, search, and `locales.test.ts` always see unmodified words.
 */

const SOFT_HYPHEN = '\u00AD';
const NBSP = '\u00A0';
/** Rendered as a break by the ribbon label's `white-space: pre-line`; a space anywhere else. */
const LINE_BREAK = '\n';

/**
 * Compound-seam soft hyphens only for single words wider than the 82px ribbon label box at 13px
 * medium. Shorter words stay unhyphenated so `text-wrap: balance` never splits them next to a space.
 */
const SHY_WORDS: Record<string, Readonly<Record<string, string>>> = {
  de: {
    Zusammenführen: `Zusammen${SOFT_HYPHEN}führen`,
    Feintypografie: `Fein${SOFT_HYPHEN}typografie`,
    Buchoptionen: `Buch${SOFT_HYPHEN}optionen`,
    Ausschießoptionen: `Ausschieß${SOFT_HYPHEN}optionen`,
    Bibliotheksressourcen: `Bibliotheks${SOFT_HYPHEN}ressourcen`,
  },
};

/**
 * Short conjunctions, articles, and prepositions bound to the following noun with a non-breaking
 * space so they move down together instead of dangling at the end of line 1.
 */
const KEEP_PHRASES: Record<string, readonly string[]> = {
  en: ['& Replace'],
  de: ['& Ersetzen'],
  es: ['de imposición', 'y reemplazar', 'la biblioteca', 'del libro'],
  fr: [
    'un fichier',
    'des cahiers',
    'et remplacer',
    'la réserve',
    'le livre',
    'les livres',
    'du livre',
  ],
  pt: ['de imposição', 'de cadernos', 'e substituir', 'da biblioteca', 'do livro'],
};

/**
 * Short labels that still take two lines, broken before the phrase, so they read like their
 * two-line neighbours ("Find / & Replace"). Each locale breaks before the same conjunction.
 */
const BREAK_BEFORE: Record<string, readonly string[]> = {
  en: ['& Paper'],
  de: ['& Papier'],
  es: ['y papel'],
  fr: ['et papier'],
  pt: ['e papel'],
};

export interface FormattedRibbonLabel {
  text: string;
  /** Plain unmodified label when soft hyphens or non-breaking spaces were inserted. */
  ariaLabel?: string;
}

function primaryLanguage(locale: string): string {
  return locale.trim().toLowerCase().split(/[-_]/)[0] || 'en';
}

function bindPhraseAtWordBoundaries(text: string, phrase: string): string {
  const [first, second] = phrase.split(' ');
  if (!first || !second) return text;
  const words = text.split(' ');
  const out: string[] = [];
  for (let i = 0; i < words.length; i++) {
    if (words[i] === first && words[i + 1] === second) {
      out.push(`${first}${NBSP}${second}`);
      i++;
    } else {
      out.push(words[i]);
    }
  }
  return out.join(' ');
}

function breakBeforePhrase(text: string, phrase: string): string {
  const [first, second] = phrase.split(' ');
  if (!first || !second) return text;
  const words = text.split(' ');
  for (let i = 1; i < words.length - 1; i++) {
    if (words[i] === first && words[i + 1] === second) {
      const rest = words.slice(i + 2);
      return [
        words.slice(0, i).join(' '),
        LINE_BREAK,
        [`${first}${NBSP}${second}`, ...rest].join(' '),
      ].join('');
    }
  }
  return text;
}

export function formatRibbonLabel(label: string, locale: string): FormattedRibbonLabel {
  const lang = primaryLanguage(locale);
  const shyMap = SHY_WORDS[lang];
  let text = label;

  if (shyMap) {
    text = text
      .split(' ')
      .map((word) => shyMap[word] ?? word)
      .join(' ');
  }

  for (const phrase of KEEP_PHRASES[lang] ?? []) {
    text = bindPhraseAtWordBoundaries(text, phrase);
  }
  for (const phrase of BREAK_BEFORE[lang] ?? []) {
    text = breakBeforePhrase(text, phrase);
  }

  return {
    text,
    ariaLabel: text !== label ? label : undefined,
  };
}

/** Strips formatting hints back to the plain catalog string. */
export function stripRibbonLabelFormatting(text: string): string {
  return text.replaceAll(SOFT_HYPHEN, '').replaceAll(NBSP, ' ').replaceAll(LINE_BREAK, ' ');
}

export function ribbonCmdProps(
  label: string,
  locale: string,
  explicitAriaLabel?: string,
): { children: string; ariaLabel?: string } {
  const formatted = formatRibbonLabel(label, locale);
  return {
    children: formatted.text,
    ariaLabel: explicitAriaLabel ?? formatted.ariaLabel,
  };
}
