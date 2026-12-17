#!/usr/bin/env node
/**
 * `make bench`: times the core and the Studio on one 3,000-chapter book and compares the result
 * with `scripts/bench-baseline.json`.
 *
 *   --core        only the Rust hot paths
 *   --studio      only the Studio in Browser WASM and Local Native
 *   --unlimited   also typeset and impose all 3,000 chapters as one book (minutes, several GiB)
 *   --update      record this run as the new baseline
 *
 * A step fails when its fastest sample, or its peak memory in the core, is over the baseline by both
 * the factor and the margin below. That needs the machine the baseline was recorded on; anywhere else the deltas are only
 * printed. Run it on an idle machine: `--update` on a busy one records the noise.
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const OUT_DIR = resolve(ROOT, 'target/bench');
const BASELINE = resolve(ROOT, 'scripts/bench-baseline.json');
const RUNTIMES = ['browser-wasm', 'local-native'];
/** One launch can be slow from start to finish, so more samples within it do not help. */
const STUDIO_LAUNCHES = 3;

/**
 * On an idle machine core timings repeat within 10% and Studio timings within 30%. A test suite
 * running beside the benchmark can double the short steps.
 */
export const MAX_SLOWDOWN = 1.3;
/** Below this many ms or MiB a ratio measures the frame clock, the scheduler or the allocator. */
export const MIN_DELTA = 20;

/** One row per metric of `baseline` and `current`, in the order of `current`. */
export function compare(baseline, current) {
  return Object.entries(current).map(([name, value]) => {
    const before = baseline[name];
    const slower =
      before !== undefined && value > before * MAX_SLOWDOWN && value - before > MIN_DELTA;
    return { name, before, value, slower };
  });
}

/** `{ group: { metric: ms } }` of the fastest samples, the timings the baseline holds. */
export function fastest(groups) {
  return Object.fromEntries(
    Object.entries(groups).map(([group, timings]) => [
      group,
      Object.fromEntries(Object.entries(timings).map(([name, timing]) => [name, timing.min_ms])),
    ]),
  );
}

/**
 * `{ metric: MiB }` of the core. The Studio's peak is printed but not compared: the renderer's
 * garbage collector moves it by a third when the machine is busy.
 */
export function peakMemory(core) {
  return Object.fromEntries(
    Object.entries(core)
      .filter(([, timing]) => timing.peak_rss_mib != null)
      .map(([name, timing]) => [name, timing.peak_rss_mib]),
  );
}

/** The fastest launch of every metric: `[{ boot: timing }, ...]` to `{ boot: timing }`. */
export function fastestLaunch(launches) {
  const best = {};
  for (const [name, timing] of launches.flatMap(Object.entries)) {
    if (!best[name] || timing.min_ms < best[name].min_ms) best[name] = timing;
  }
  return best;
}

function run(command, args, options = {}) {
  const { status, error } = spawnSync(command, args, { stdio: 'inherit', cwd: ROOT, ...options });
  if (error) throw error;
  if (status !== 0) process.exit(status ?? 1);
}

const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'));

function main(flags) {
  const known = ['--core', '--studio', '--unlimited', '--update'];
  const unknown = flags.filter((flag) => !known.includes(flag));
  if (unknown.length > 0) {
    console.error(`bench: unknown option ${unknown.join(' ')}; use ${known.join(', ')}`);
    process.exit(2);
  }
  const all = !flags.includes('--core') && !flags.includes('--studio');
  mkdirSync(OUT_DIR, { recursive: true });

  const groups = {};
  if (all || flags.includes('--core')) {
    const book = spawnSync('node', ['web/bench/large-book.mjs'], { cwd: ROOT, encoding: 'utf8' });
    if (book.status !== 0) throw new Error(book.stderr);
    const out = resolve(OUT_DIR, 'core.json');
    run('cargo', [
      'bench', '-p', 'quire-cli', '--bench', 'hot_paths', '--',
      '--book', book.stdout.trim(), '--out', out,
      ...(flags.includes('--unlimited') ? ['--unlimited'] : []),
    ]);
    groups.core = readJson(out);
  }
  if (all || flags.includes('--studio')) {
    const playwright = (...args) =>
      run('pnpm', ['exec', 'playwright', 'test', '-c', 'bench/playwright.config.ts', ...args], {
        cwd: resolve(ROOT, 'web'),
      });
    playwright('studio.bench.ts', `--repeat-each=${STUDIO_LAUNCHES}`);
    if (flags.includes('--unlimited')) playwright('unlimited.bench.ts');
    for (const runtime of RUNTIMES) {
      const launches = Array.from({ length: STUDIO_LAUNCHES }, (_, i) =>
        readJson(resolve(OUT_DIR, `studio-${runtime}-${i}.json`)),
      );
      groups[runtime] = fastestLaunch(launches.map((launch) => launch.timings));
      console.log(`${runtime} peak memory: ${launches.map((launch) => launch.peak_rss_mib).join(', ')} MiB`);
    }
  }

  const machine = `${os.cpus()[0]?.model.trim()}, ${os.cpus().length} threads, ${os.platform()}`;
  const baseline = existsSync(BASELINE) ? readJson(BASELINE) : { machine, metrics: {} };
  const sameMachine = baseline.machine === machine;
  const current = fastest(groups);
  if (groups.core) current['core peak MiB'] = peakMemory(groups.core);
  let slower = 0;
  for (const [group, metrics] of Object.entries(current)) {
    console.log(`\n${group.padEnd(26)}${'baseline'.padStart(12)}${'now'.padStart(12)}${'change'.padStart(10)}`);
    for (const row of compare(baseline.metrics[group] ?? {}, metrics)) {
      const change = row.before ? `${((row.value / row.before - 1) * 100).toFixed(0)}%` : 'new';
      console.log(
        `${row.name.padEnd(26)}${String(row.before ?? '-').padStart(12)}${String(row.value).padStart(12)}${change.padStart(10)}${row.slower ? '  slower' : ''}`,
      );
      if (row.slower) slower += 1;
    }
  }

  if (flags.includes('--update')) {
    // A partial run on the same machine keeps the groups it did not time.
    const kept = sameMachine ? baseline.metrics : {};
    const merged = Object.entries(current).map(([group, metrics]) => [group, { ...kept[group], ...metrics }]);
    const next = { machine, metrics: { ...kept, ...Object.fromEntries(merged) } };
    writeFileSync(BASELINE, `${JSON.stringify(next, null, 2)}\n`);
    console.log('\nRecorded scripts/bench-baseline.json');
  } else if (!sameMachine) {
    console.log(`\nThe baseline is from another machine (${baseline.machine}), so nothing fails here.`);
  } else if (slower > 0) {
    console.error(`\nbench: ${slower} results are over ${MAX_SLOWDOWN} times the baseline`);
    process.exit(1);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
