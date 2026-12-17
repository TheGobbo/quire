#!/usr/bin/env node
// Cut a Quire release: stamp the CalVer version into the workspace and CHANGELOG.md, run
// `make check`, commit and tag. Zero dependencies, Node 22+.
//
//   node scripts/release.mjs [YYYY.MM.DD[.N]] [--push] [--dry-run] [--no-check]
//
// The tag, `/release.json` and the UI use ISO CalVer; `Cargo.toml` stores the SemVer form
// (see web/scripts/workspace-meta.mjs).

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { calVerToSemVer, repoRoot } from '../web/scripts/workspace-meta.mjs';
import { stampChangelog } from './changelog.mjs';

const USAGE = `Usage: node scripts/release.mjs [YYYY.MM.DD[.N]] [options]

Version defaults to today's UTC date.

Options:
  --push      Atomically push main and the tag to origin after tagging
  --dry-run   Print the planned edits and commands; change nothing
  --no-check  Skip \`make audit\` and \`make check\`
  -h, --help  Show this help`;

const log = (msg) => console.log(`[release] ${msg}`);

function fail(msg) {
  console.error(`[release] error: ${msg}`);
  process.exit(1);
}

function parseArgs(argv) {
  const opts = { version: '', push: false, dryRun: false, check: true };
  for (const arg of argv) {
    if (arg === '-h' || arg === '--help') {
      console.log(USAGE);
      process.exit(0);
    } else if (arg === '--push') opts.push = true;
    else if (arg === '--dry-run') opts.dryRun = true;
    else if (arg === '--no-check') opts.check = false;
    else if (arg.startsWith('-') || opts.version) {
      console.error(`[release] error: unexpected argument "${arg}"\n\n${USAGE}`);
      process.exit(2);
    } else opts.version = arg;
  }
  opts.version ||= new Date().toISOString().slice(0, 10).replaceAll('-', '.');
  return opts;
}

/** Read-only git query; returns trimmed stdout, or null on failure. */
function git(args, timeout = 0) {
  const r = spawnSync('git', args, {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout,
    env: { ...process.env, GIT_TERMINAL_PROMPT: '0' },
  });
  return r.status === 0 ? r.stdout.trim() : null;
}

/** Tags taken locally and on origin. Warns and uses local tags only when origin is unreachable. */
function takenTags() {
  const taken = new Set((git(['tag', '--list']) ?? '').split('\n').filter(Boolean));
  const remote = git(['ls-remote', '--tags', '--refs', 'origin'], 20_000);
  if (remote === null) log('warning: origin unreachable; checking local tags only');
  for (const line of (remote ?? '').split('\n')) {
    const ref = line.split('\t')[1];
    if (ref?.startsWith('refs/tags/')) taken.add(ref.slice('refs/tags/'.length));
  }
  return taken;
}

function checkTagFree(version) {
  const taken = takenTags();
  if (!taken.has(version)) return;
  const base = version.split('.').slice(0, 3).join('.');
  let n = 2;
  while (taken.has(`${base}.${n}`)) n++;
  fail(`tag ${version} already exists. For a same-day hotfix use ${base}.${n}`);
}

function checkTree(dryRun, willPush) {
  const problems = [];
  const branch = git(['rev-parse', '--abbrev-ref', 'HEAD']);
  if (branch !== 'main') problems.push(`current branch is "${branch}", not main`);
  if (git(['status', '--porcelain'])) problems.push('working tree is not clean');

  const fetched = git(['fetch', 'origin', 'main'], 20_000);
  if (fetched === null) {
    if (willPush && !dryRun) problems.push('origin is unreachable; cannot verify main is up to date');
    else log('warning: could not fetch origin/main; skipping upstream ancestry check');
  } else if (git(['merge-base', '--is-ancestor', 'origin/main', 'HEAD']) === null) {
    problems.push('local main is behind origin/main (pull or rebase first)');
  }

  for (const p of problems) {
    if (!dryRun) fail(p);
    log(`warning: ${p}`);
  }
}

/** One planned file edit: replace `from` with `to` in `file` (repo-relative). */
function edit(file, fn) {
  const abs = path.join(repoRoot, file);
  const [next, from, to] = fn(fs.readFileSync(abs, 'utf8'));
  return { file, abs, next, from, to };
}

function cargoEdit(semVer) {
  return edit('Cargo.toml', (text) => {
    const section = /^\[workspace\.package\][^\n]*\n((?:(?!\[)[^\n]*\n)*)/m.exec(text);
    const line = section && /^version\s*=\s*"([^"]*)"/m.exec(section[1]);
    if (!section || !line) fail('Cargo.toml [workspace.package] has no version line');
    const start = section.index + section[0].length - section[1].length + line.index;
    const updated = `version = "${semVer}"`;
    return [text.slice(0, start) + updated + text.slice(start + line[0].length), line[1], semVer];
  });
}

function sitemapEdit(date) {
  return edit('web/public/sitemap.xml', (text) => {
    const old = [...new Set([...text.matchAll(/<lastmod>([^<]*)<\/lastmod>/g)].map((m) => m[1]))];
    return [text.replace(/<lastmod>[^<]*<\/lastmod>/g, `<lastmod>${date}</lastmod>`), old.join(', '), date];
  });
}

function manifestEdit(version) {
  return edit('web/public/release.json', (text) => {
    const manifest = { version, assets: {} };
    let old = '(unparsable)';
    try {
      old = JSON.parse(text).version;
    } catch {}
    return [`${JSON.stringify(manifest, null, 2)}\n`, old, version];
  });
}

function changelogEdit(version) {
  let notes = '';
  const planned = edit('CHANGELOG.md', (text) => {
    const stamped = stampChangelog(text, version);
    notes = stamped.notes;
    return [stamped.text, 'Unreleased', version];
  });
  return { ...planned, notes };
}

/** Run a mutating command, or only print it in dry-run. Throws on failure. */
function run(dryRun, cmd, args) {
  const shown = [cmd, ...args]
    .map((a) => (a.length > 80 ? `${a.slice(0, 60)}...` : a))
    .map((a) => (/[\s"]/.test(a) ? JSON.stringify(a) : a))
    .join(' ');
  log(`${dryRun ? 'would run' : 'run'}: ${shown}`);
  if (dryRun) return;
  const r = spawnSync(cmd, args, { cwd: repoRoot, stdio: 'inherit' });
  if (r.status !== 0) {
    throw new Error(`${shown} failed${r.error ? `: ${r.error.message}` : ''}`);
  }
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const { version, dryRun } = opts;
  let semVer = '';
  try {
    semVer = calVerToSemVer(version);
  } catch (err) {
    fail(err instanceof Error ? err.message : String(err));
  }
  const date = version.split('.').slice(0, 3).join('-');
  log(`${dryRun ? 'dry run: ' : ''}Quire ${version} (Cargo ${semVer})`);

  checkTagFree(version);
  checkTree(dryRun, opts.push);

  let changelog;
  try {
    changelog = changelogEdit(version);
  } catch (err) {
    fail(err instanceof Error ? err.message : String(err));
  }
  const edits = [cargoEdit(semVer), sitemapEdit(date), manifestEdit(version), changelog];
  const tracked = [...edits.map((e) => e.file), 'Cargo.lock'];
  let committed = false;

  try {
    for (const e of edits) {
      log(`${dryRun ? 'would edit' : 'edit'} ${e.file}: ${e.from} → ${e.to}`);
      if (!dryRun) fs.writeFileSync(e.abs, e.next);
    }

    run(dryRun, 'cargo', ['update', '--workspace']);
    if (opts.check) run(dryRun, 'make', ['audit', 'check']);
    run(dryRun, 'git', ['add', ...tracked]);
    run(dryRun, 'git', ['commit', '-m', `release: ${version}`]);
    committed = true;
    // Verbatim: git's default cleanup drops lines that start with `#`, the headings of the notes.
    run(dryRun, 'git', [
      'tag', '-a', version, '--cleanup=verbatim', '-m', `Quire ${version}`, '-m', changelog.notes,
    ]);

    const pushArgs = ['push', '--atomic', 'origin', 'main', `refs/tags/${version}`];
    if (opts.push) run(dryRun, 'git', pushArgs);
    else log(`next: git ${pushArgs.join(' ')}`);
    log(dryRun ? 'dry run complete; nothing changed' : `tagged ${version}`);
  } catch (err) {
    if (!dryRun && !committed) {
      log('rolling back uncommitted version edits');
      spawnSync('git', ['restore', '--staged', '--worktree', '--', ...tracked], {
        cwd: repoRoot,
        stdio: 'inherit',
      });
    }
    fail(err instanceof Error ? err.message : String(err));
  }
}

main();
