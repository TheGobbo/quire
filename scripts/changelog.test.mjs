import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { stampChangelog } from './changelog.mjs';

const FILE = '# Changelog\n\nIntro.\n\n## Unreleased\n\n### New\n\n- One.\n\n## 2026.11.29\n\nFirst.\n';

test('stamping renames only the Unreleased heading and returns only its section', () => {
  const { text, notes } = stampChangelog(FILE, '2026.12.20');
  assert.equal(text, FILE.replace('## Unreleased', '## 2026.12.20'));
  assert.equal(notes, '### New\n\n- One.');
});

test('the last section of the file ends at the end of the file', () => {
  assert.equal(stampChangelog('## Unreleased\n\n- Only.\n', '2026.12.20').notes, '- Only.');
});

test('a release without notes is refused', () => {
  assert.throws(() => stampChangelog('# Changelog\n\n## 2026.11.29\n\nFirst.\n', '2026.12.20'), /no "## Unreleased"/);
  assert.throws(() => stampChangelog('## Unreleased\n\n## 2026.11.29\n\nFirst.\n', '2026.12.20'), /empty/);
});

test('git keeps the headings of the notes in the tag body that release.yml reads', () => {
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
