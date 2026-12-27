// The release tag and GitHub page share the same short list. Everything else stays in CHANGELOG.md.
const HIGHLIGHTS = '### Highlights';
// The 2026.12.27 release fits six one-line changes. Leave room for longer control names.
const MAX_BULLETS = 6;
const MAX_LINE = 100;

export function releaseHighlights(text, version) {
  const heading = `## ${version}`;
  const lines = text.split(/\r?\n/);
  const start = lines.indexOf(heading);
  if (start < 0) throw new Error(`CHANGELOG.md has no "${heading}" section to release`);
  if (lines.lastIndexOf(heading) !== start)
    throw new Error(`CHANGELOG.md has more than one "${heading}" section, merge them first`);

  const next = lines.findIndex((line, i) => i > start && line.startsWith('## '));
  const section = lines.slice(start + 1, next < 0 ? undefined : next);
  const title = section.indexOf(HIGHLIGHTS);
  if (title < 0 || title !== section.lastIndexOf(HIGHLIGHTS))
    throw new Error(`Add exactly one "${HIGHLIGHTS}" under "${heading}" in CHANGELOG.md`);

  const bullets = [];
  for (const line of section.slice(title + 1)) {
    if (line.startsWith('### ')) break;
    if (!line.trim()) continue;
    if (line.startsWith('- ')) bullets.push(line.trimEnd());
    else if (bullets.length && /^  \S/.test(line) && !/^  [-*] /.test(line))
      bullets[bullets.length - 1] += ' ' + line.trim();
    else throw new Error(`Use "- **Feature** what changed." under "${HIGHLIGHTS}". Move details to "### Details".`);
  }
  if (!bullets.length || bullets.length > MAX_BULLETS)
    throw new Error(`Use 1 to ${MAX_BULLETS} bullets under "${HIGHLIGHTS}" in CHANGELOG.md`);
  for (const bullet of bullets) {
    if (!/^- \*\*[^*]+\*\* \S/.test(bullet))
      throw new Error(`Start each highlight with a bold label, like "- **Proofing** shows changes in context."`);
    if (bullet.length > MAX_LINE)
      throw new Error(`Keep each highlight to ${MAX_LINE} characters including Markdown. Move details to "### Details".`);
  }
  return `${HIGHLIGHTS}\n\n${bullets.join('\n')}`;
}

/** Stamping leaves the original detail and line wrapping in the file. */
export function stampChangelog(text, version) {
  const notes = releaseHighlights(text, 'Unreleased');
  return { text: text.replace(/^## Unreleased$/m, `## ${version}`), notes };
}
