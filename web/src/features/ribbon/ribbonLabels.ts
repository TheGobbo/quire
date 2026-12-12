/**
 * Two-line ribbon command label typography (soft hyphens at German compound seams, non-breaking
 * spaces for short function words, and static wide-slot hints for strings that need
 * `--q-ribbon-btn-w-wide`). Locale catalogs remain plain text so tooltips, aria-labels, search,
 * and `locales.test.ts` always see unmodified words.
 */

const SOFT_HYPHEN = '\u00AD';
const NBSP = '\u00A0';

/**
 * Compound-seam soft hyphens only for single words wider than the 82px ribbon label box at 13px
 * medium. Shorter words stay unhyphenated so `text-wrap: balance` never splits them next to a space.
 */
const SHY_WORDS: Record<string, Readonly<Record<string, string>>> = {
  de: {
    Umbenennen: `Um${SOFT_HYPHEN}benennen`,
    Zusammenführen: `Zusammen${SOFT_HYPHEN}führen`,
    Feintypografie: `Fein${SOFT_HYPHEN}typografie`,
    Buchoptionen: `Buch${SOFT_HYPHEN}optionen`,
    Ausschießoptionen: `Ausschieß${SOFT_HYPHEN}optionen`,
    herunterladen: `herunter${SOFT_HYPHEN}laden`,
  },
};

/**
 * Short conjunctions, articles, and prepositions bound to the following noun with a non-breaking
 * space so they move down together instead of dangling at the end of line 1.
 */
const KEEP_PHRASES: Record<string, readonly string[]> = {
  en: ['& Replace'],
  de: ['& Ersetzen'],
  es: ['de imposición', 'de lectura', 'y reemplazar', 'del libro'],
  fr: [
    'un manuscrit',
    'des cahiers',
    'de lecture',
    'et remplacer',
    'le livre',
    'les livres',
    'du livre',
  ],
  pt: ['de imposição', 'de cadernos', 'de leitura', 'e substituir', 'do livro'],
};

/** Commands whose label needs `--q-ribbon-btn-w-wide` (104px) to stay within two lines. */
const WIDE_LABELS: Record<string, ReadonlySet<string>> = {
  de: new Set(['PDF herunterladen']),
  fr: new Set(['Rechercher et remplacer']),
  pt: new Set(['Excluir páginas acessórias']),
};

export interface FormattedRibbonLabel {
  text: string;
  wide: boolean;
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

  const wide = WIDE_LABELS[lang]?.has(label) ?? false;
  return {
    text,
    wide,
    ariaLabel: text !== label ? label : undefined,
  };
}

/** Strips formatting hints back to the plain catalog string. */
export function stripRibbonLabelFormatting(text: string): string {
  return text.replaceAll(SOFT_HYPHEN, '').replaceAll(NBSP, ' ');
}

export function ribbonCmdProps(
  label: string,
  locale: string,
  wideClassName: string,
  explicitAriaLabel?: string,
): { children: string; className?: string; ariaLabel?: string } {
  const formatted = formatRibbonLabel(label, locale);
  return {
    children: formatted.text,
    className: formatted.wide ? wideClassName : undefined,
    ariaLabel: explicitAriaLabel ?? formatted.ariaLabel,
  };
}
