// mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::default, font_family)
export const DEFAULT_FONT_FAMILY = 'Liberation Serif';

/** Strips punctuation and case so font family names can be matched against uploaded filenames. */
export function normalizeFontToken(value: string): string {
  return value.toLowerCase().replace(/[^a-z0-9]/g, '');
}

function fontFileToken(filename: string): string {
  return normalizeFontToken(filename.replace(/\.[^.]+$/, ''));
}

/**
 * The loaded family an uploaded font file belongs to, matched by name: the family whose token the
 * filename contains, longest first, so `EBGaramond12-Regular.ttf` reads as "EB Garamond 12" and
 * not "EB Garamond". Null when no family name appears in the filename.
 */
export function fontFileFamily(filename: string, families: readonly string[]): string | null {
  const fileToken = fontFileToken(filename);
  let best: string | null = null;
  let bestLen = 0;
  for (const fam of families) {
    const famToken = normalizeFontToken(fam);
    if (famToken.length > bestLen && fileToken.includes(famToken)) {
      best = fam;
      bestLen = famToken.length;
    }
  }
  return best;
}

/** Family names as the core matches them: case and surrounding space do not count. */
function sameFontFamily(a: string, b: string): boolean {
  return a.trim().toLowerCase() === b.trim().toLowerCase();
}

/**
 * True when font file `filename` carries a face of `family`. `familiesByFile` holds the family
 * names the core parsed from each file (`LocalAssetListing.font_families`) and decides for every
 * file it lists, so a filename unlike its family (`times.ttf` for "Times New Roman") and a
 * collection with several families both count. A file missing from it falls back to the
 * filename match of `fontFileFamily`.
 */
function fontFileHasFamily(
  filename: string,
  family: string,
  families: readonly string[],
  familiesByFile: Readonly<Record<string, readonly string[]>> | undefined,
): boolean {
  const parsed =
    familiesByFile && Object.hasOwn(familiesByFile, filename) ? familiesByFile[filename] : null;
  if (parsed) return parsed.some((name) => sameFontFamily(name, family));
  return fontFileFamily(filename, families) === family;
}

/**
 * True when removing `filename` takes the last uploaded face of `family` with it. The bundled
 * default family always keeps its faces.
 */
export function removesLastFontFace(
  filename: string,
  family: string,
  files: readonly string[],
  families: readonly string[],
  familiesByFile?: Readonly<Record<string, readonly string[]>>,
): boolean {
  if (
    family === DEFAULT_FONT_FAMILY ||
    !fontFileHasFamily(filename, family, families, familiesByFile)
  ) {
    return false;
  }
  return !files.some(
    (other) => other !== filename && fontFileHasFamily(other, family, families, familiesByFile),
  );
}

/**
 * Summarizes the font family names registered by an upload for toast feedback.
 * Prefers newly added families, falls back to filename-matched families (for overwrites),
 * and truncates beyond three families with an ellipsis.
 */
export function summarizeRegisteredFamilies(
  prevFamilies: ReadonlySet<string>,
  nextFamilies: readonly string[],
  filenames: readonly string[],
  fallbackName: string,
): string {
  const added = nextFamilies.filter((fam) => !prevFamilies.has(fam));
  let chosen = added;
  if (chosen.length === 0 && nextFamilies.length > 0) {
    const fileTokens = filenames.map(fontFileToken);
    chosen = nextFamilies.filter((fam) => {
      const famToken = normalizeFontToken(fam);
      return famToken.length > 0 && fileTokens.some((ft) => ft.includes(famToken));
    });
  }
  if (chosen.length === 0) {
    return fallbackName;
  }
  return chosen.length > 3 ? `${chosen.slice(0, 3).join(', ')}…` : chosen.join(', ');
}
