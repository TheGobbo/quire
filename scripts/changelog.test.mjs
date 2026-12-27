import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { releaseHighlights, stampChangelog } from './changelog.mjs';

const FIRST = '- **Page numbers** can start at any chapter.';
const SECOND = '- **Proofing** shows changes in context.';
const SUMMARY = `### Highlights\n\n${FIRST}\n${SECOND}`;
const FILE = `# Changelog\n\n## Unreleased\n\n${SUMMARY}\n\n### Details\n\n- Full notes.\n\n## 2026.11.29\n\nOlder.\n`;

test('a release tag and the published page use the same highlights and leave details in the file', () => {
  for (const newline of ['\n', '\r\n']) {
    const file = FILE.replaceAll('\n', newline);
    const { text, notes } = stampChangelog(file, '2026.12.20');
    assert.equal(text, file.replace('## Unreleased', '## 2026.12.20'));
    assert.equal(notes, SUMMARY);
    assert.equal(releaseHighlights(text, '2026.12.20'), notes);
  }
});

test('one wrapped change can end a file and is published on one line', () => {
  const file = '## Unreleased\n\n### Highlights\n\n- **Page numbers** can start\n  at any chapter.\n';
  assert.equal(stampChangelog(file, '2026.12.20').notes, `### Highlights\n\n${FIRST}`);
});

test('missing or duplicate headings never fall back to publishing the full changelog', () => {
  const stamp = (file) => stampChangelog(file, '2026.12.20');
  assert.throws(() => stamp('## 2026.11.29\n'), /no "## Unreleased"/);
  assert.throws(() => stamp(`${FILE}\n## Unreleased\n`), /more than one "## Unreleased"/);
  assert.throws(() => stamp(`## Unreleased\n\n- Details.\n\n## 2026.11.29\n${SUMMARY}`), /### Highlights/);
  assert.throws(() => stamp(`## Unreleased\n${SUMMARY}\n${SUMMARY}`), /### Highlights/);
  assert.throws(() => releaseHighlights('## 2026.12.20\n- Full notes.', '2026.12.20'), /### Highlights/);
});

test('highlights stay a short list of labelled changes, even when wrapped', () => {
  const stamp = (bullets) => stampChangelog(`## Unreleased\n### Highlights\n${bullets}\n### Details\n- More.\n`, '2026.12.20');
  const full = FIRST.padEnd(100, 'x');
  assert.equal(stamp(Array(6).fill(full).join('\n')).notes.split('\n').length, 8);
  assert.throws(() => stamp(''), /1 to 6/);
  assert.throws(() => stamp(Array(7).fill(FIRST).join('\n')), /1 to 6/);
  assert.throws(() => stamp(`${full}\n  more`), /100 characters/);
  for (const text of ['A paragraph.', '- No label.', '- **Only a label**', `${FIRST}\n  - Nested.`])
    assert.throws(() => stamp(text), /highlight|Highlights/);
});

test('git preserves the Highlights heading in the annotated tag', () => {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'quire-changelog-'));
  const git = (...args) =>
    execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args], { cwd, encoding: 'utf8' });
  try {
    git('init', '-q');
    git('commit', '-q', '--allow-empty', '-m', 'release: 2026.12.20');
    const { notes } = stampChangelog(FILE, '2026.12.20');
    git('tag', '-a', '2026.12.20', '--cleanup=verbatim', '-m', 'Quire 2026.12.20', '-m', notes);
    assert.equal(git('tag', '-l', '--format=%(contents:body)', '2026.12.20').trim(), notes);
  } finally {
    fs.rmSync(cwd, { recursive: true, force: true });
  }
});
