// CHANGELOG.md is the one source of release notes. `make release` stamps its `## Unreleased` section
// with the version and copies it into the tag; release.yml prints the tag body in the GitHub release.

const HEADING = '## Unreleased';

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
  lines[start] = `## ${version}`;
  return { text: lines.join('\n'), notes: unwrap(section).join('\n').trim() };
}
