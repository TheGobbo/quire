// CHANGELOG.md is the one source of release notes. `make release` stamps its `## Unreleased` section
// with the version and copies `### Highlights` (when present, otherwise the whole section) into the
// tag; release.yml prints the tag body on the GitHub release and links back to CHANGELOG.md.

const HEADING = '## Unreleased';
const HIGHLIGHTS_HEADING = '### Highlights';

/** Joins wrapped lines: a GitHub release shows every newline inside a paragraph as a line break. */
function unwrap(lines) {
  const out = [];
  for (const line of lines) {
    const last = out.at(-1);
    const startsBlock = !line.trim() || /^\s*([-*] |\d+\. |#)/.test(line);
    if (startsBlock || !last?.trim() || last.startsWith('#')) out.push(line);
    else out[out.length - 1] = `${last} ${line.trim()}`;
  }
  return out;
}

/** Extracts `### Highlights` when present so GitHub Releases stay concise while CHANGELOG.md keeps full details. */
function releaseSummaryLines(section) {
  const start = section.findIndex((line) => line.trim() === HIGHLIGHTS_HEADING);
  if (start < 0) return section;
  const end = section.findIndex((line, i) => i > start && line.startsWith('### '));
  return section.slice(start, end < 0 ? undefined : end);
}

/** Stamps the Unreleased section as `version`. Returns the new file text and the notes for the tag. */
export function stampChangelog(text, version) {
  const lines = text.split('\n');
  const start = lines.indexOf(HEADING);
  if (start < 0) throw new Error(`CHANGELOG.md has no "${HEADING}" section to release`);
  if (lines.indexOf(HEADING, start + 1) > 0) {
    throw new Error(`CHANGELOG.md has more than one "${HEADING}" section; merge them first`);
  }
  const next = lines.findIndex((line, i) => i > start && line.startsWith('## '));
  const section = lines.slice(start + 1, next < 0 ? undefined : next);
  if (!section.some((line) => line.trim() && !line.startsWith('#')))
    throw new Error(`the "${HEADING}" section of CHANGELOG.md is empty`);
  const summary = releaseSummaryLines(section);
  if (!summary.some((line) => line.trim() && !line.startsWith('#')))
    throw new Error(`the "${HIGHLIGHTS_HEADING}" subsection of CHANGELOG.md is empty`);
  lines[start] = `## ${version}`;
  return { text: lines.join('\n'), notes: unwrap(summary).join('\n').trim() };
}
