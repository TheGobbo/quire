// CHANGELOG.md is the one source of release notes. `make release` stamps its `## Unreleased` section
// with the version and copies it into the tag; release.yml prints the tag body in the GitHub release.

const HEADING = '## Unreleased';

/** Stamps the Unreleased section as `version`. Returns the new file text and the section's body. */
export function stampChangelog(text, version) {
  const lines = text.split('\n');
  const start = lines.indexOf(HEADING);
  if (start < 0) throw new Error(`CHANGELOG.md has no "${HEADING}" section to release`);
  const next = lines.findIndex((line, i) => i > start && line.startsWith('## '));
  const notes = lines.slice(start + 1, next < 0 ? undefined : next).join('\n').trim();
  if (!notes) throw new Error(`the "${HEADING}" section of CHANGELOG.md is empty`);
  lines[start] = `## ${version}`;
  return { text: lines.join('\n'), notes };
}
