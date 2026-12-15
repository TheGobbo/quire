#!/usr/bin/env node
// Prune stale Cargo target artifacts unused for N days while preserving recently used builds,
// top-level binaries, locks, and unmanaged directories. Handles Cargo 1.100+ `build/<pkg>/<hash>`
// layouts as well as legacy `deps/`, `.fingerprint/`, `build/<pkg>-<hash>`, and `incremental/`.
// Zero dependencies, Node 22+.
//
//   node scripts/prune-target.mjs [--days N] [--target-dir PATH] [--dry-run]

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { repoRoot } from '../web/scripts/workspace-meta.mjs';

const MS_PER_DAY = 86_400_000;
const CACHEDIR_TAG_PREFIX = 'Signature: 8a477f597d28d172789f06886806bc55';
const CACHEDIR_TAG_CARGO_MARKER = 'created by cargo';
const HASH_DIR_RE = /^[0-9a-f]{16}$/;
const LEGACY_HASHED_DIR_RE = /-[0-9a-f]{16}$/;
const DEFAULT_DAYS = 7;
const DEFAULT_UNMANAGED_WARN_BYTES = 100 * 1024 * 1024; // 100 MiB
const DEFAULT_REMAINING_WARN_BYTES = 20 * 1024 * 1024 * 1024; // 20 GiB

const PROFILE_LOCK_FILES = ['.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock'];
const KNOWN_CARGO_TOP_DIRS = new Set(['doc', 'package', 'tmp']);

const USAGE = `Usage: node scripts/prune-target.mjs [options]

Prune stale Cargo target artifacts unused for N days while keeping recently used builds,
top-level binaries, locks, and unmanaged directories intact. Run when no Cargo build is
active in the target directory.

Last-used time is the newer of each file's mtime and atime (falls back to mtime on
noatime filesystems).

Options:
  --days <N>        Age threshold in days (default: ${DEFAULT_DAYS}; 0 prunes all prunable caches)
  --target-dir <P>  Cargo target directory (default: $CARGO_TARGET_DIR or <repo>/target)
  --dry-run         Report what would be removed without deleting anything
  -h, --help        Show this help`;

const log = (msg) => console.log(`[prune-target] ${msg}`);

/**
 * Format a byte count using binary units matching `build-wasm.mjs`.
 * @param {number} bytes
 * @returns {string}
 */
export function formatBytes(bytes) {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GiB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

function usageError(msg) {
  const err = new Error(msg);
  err.code = 'USAGE';
  return err;
}

/**
 * Parse CLI arguments. Throws an Error with `code = 'USAGE'` on invalid input, or returns
 * `{ help: true }` when `-h`/`--help` is passed.
 * @param {string[]} argv
 * @param {NodeJS.ProcessEnv} [env]
 */
export function parseArgs(argv, env = process.env) {
  const defaultTargetDir = env.CARGO_TARGET_DIR
    ? path.resolve(env.CARGO_TARGET_DIR)
    : path.join(repoRoot, 'target');
  const opts = {
    days: DEFAULT_DAYS,
    targetDir: defaultTargetDir,
    explicitTargetDir: false,
    dryRun: false,
    help: false,
  };

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '-h' || arg === '--help') {
      opts.help = true;
      return opts;
    }
    if (arg === '--dry-run') {
      opts.dryRun = true;
      continue;
    }
    if (arg === '--days' || arg.startsWith('--days=')) {
      const raw = arg === '--days' ? argv[++i] : arg.slice('--days='.length);
      if (raw === undefined || !/^\d+(?:\.\d+)?$/.test(raw)) {
        throw usageError(`invalid --days value "${raw ?? ''}" (expected non-negative number)`);
      }
      const parsed = Number(raw);
      if (!Number.isFinite(parsed) || parsed < 0) {
        throw usageError(`invalid --days value "${raw}" (expected non-negative number)`);
      }
      opts.days = parsed;
      continue;
    }
    if (arg === '--target-dir' || arg.startsWith('--target-dir=')) {
      const raw = arg === '--target-dir' ? argv[++i] : arg.slice('--target-dir='.length);
      if (!raw || raw.startsWith('-')) {
        throw usageError(`invalid or missing value for --target-dir ("${raw ?? ''}")`);
      }
      opts.targetDir = path.resolve(raw);
      opts.explicitTargetDir = true;
      continue;
    }
    throw usageError(`unexpected argument "${arg}"`);
  }

  return opts;
}

function lstatSafe(filePath) {
  try {
    return fs.lstatSync(filePath, { bigint: true });
  } catch (err) {
    if (err && err.code === 'ENOENT') return null;
    throw err;
  }
}

function readdirSafe(dirPath) {
  try {
    return fs.readdirSync(dirPath, { withFileTypes: true });
  } catch (err) {
    if (err && err.code === 'ENOENT') return [];
    throw err;
  }
}

function hasRustcInfo(dirPath) {
  const infoStat = lstatSafe(path.join(dirPath, '.rustc_info.json'));
  return Boolean(infoStat?.isFile());
}

/**
 * Check whether `dirPath` carries a Cargo target root marker: either a `CACHEDIR.TAG` regular
 * file written by Cargo (standard signature + "created by cargo") or `.rustc_info.json`.
 * @param {string} dirPath
 * @returns {boolean}
 */
export function isCargoTargetRoot(dirPath) {
  const tagPath = path.join(dirPath, 'CACHEDIR.TAG');
  const tagStat = lstatSafe(tagPath);
  if (tagStat?.isFile()) {
    try {
      const fd = fs.openSync(tagPath, 'r');
      try {
        const buf = Buffer.alloc(256);
        const read = fs.readSync(fd, buf, 0, buf.length, 0);
        const head = buf.subarray(0, read).toString('utf8');
        if (
          head.startsWith(CACHEDIR_TAG_PREFIX) &&
          head.toLowerCase().includes(CACHEDIR_TAG_CARGO_MARKER)
        ) {
          return true;
        }
      } finally {
        fs.closeSync(fd);
      }
    } catch {
      // Fall through to `.rustc_info.json` check.
    }
  }

  return hasRustcInfo(dirPath);
}

/**
 * Measure total bytes (deduplicating hard-linked inodes with BigInt dev/ino keys so NTFS 64-bit
 * file IDs stay exact) and last-used timestamp without following symlinks.
 *
 * For regular files, last-used is `max(mtimeMs, atimeMs)` so Cargo `Fresh` artifact reuse
 * (which updates file atime on relatime/atime mounts without changing mtime) keeps active
 * dependencies alive. Directories use `mtimeMs` only so scanning with `readdirSync` never
 * refreshes their apparent age.
 * @param {string} entryPath
 * @param {Set<string>} [seenInodes]
 * @param {Set<string>} [skipPaths]
 */
function measureTree(entryPath, seenInodes = new Set(), skipPaths = null, excludeInodes = null) {
  if (skipPaths?.has(entryPath)) {
    return { bytes: 0, lastUsedMs: 0 };
  }
  const st = lstatSafe(entryPath);
  if (!st) return { bytes: 0, lastUsedMs: 0 };

  const mtimeMs = Number(st.mtimeMs);
  if (st.isSymbolicLink()) {
    return { bytes: 0, lastUsedMs: mtimeMs };
  }
  if (!st.isDirectory()) {
    let bytes = Number(st.size);
    if (st.nlink > 1n && st.ino !== 0n) {
      const key = `${st.dev}:${st.ino}`;
      if (excludeInodes?.has(key) || seenInodes.has(key)) bytes = 0;
      else seenInodes.add(key);
    }
    const atimeMs = Number(st.atimeMs);
    return { bytes, lastUsedMs: Math.max(mtimeMs, atimeMs) };
  }

  let bytes = 0;
  let lastUsedMs = mtimeMs;
  for (const child of readdirSafe(entryPath)) {
    const childPath = path.join(entryPath, child.name);
    if (skipPaths?.has(childPath)) continue;
    const sub = measureTree(childPath, seenInodes, skipPaths, excludeInodes);
    bytes += sub.bytes;
    if (sub.lastUsedMs > lastUsedMs) lastUsedMs = sub.lastUsedMs;
  }
  return { bytes, lastUsedMs };
}

/**
 * Cargo creates at least one `.cargo-*lock` regular file in every real profile directory.
 * Requiring that marker prevents treating unmanaged folders that happen to contain `deps/` or
 * `build/` as Cargo profiles.
 */
function isProfileDir(dirPath) {
  return PROFILE_LOCK_FILES.some((name) => {
    const st = lstatSafe(path.join(dirPath, name));
    return Boolean(st?.isFile() && !st.isSymbolicLink());
  });
}

function isStale(lastUsedMs, cutoffMs, days) {
  return days === 0 ? lastUsedMs <= cutoffMs : lastUsedMs < cutoffMs;
}

function removeEntrySafe(targetPath, dryRun) {
  if (dryRun) return null;
  try {
    fs.rmSync(targetPath, { recursive: true, force: true, maxRetries: 3, retryDelay: 50 });
    return null;
  } catch (err) {
    return err instanceof Error ? err.message : String(err);
  }
}

function removeIfEmptyDir(dirPath, dryRun) {
  if (dryRun) return;
  try {
    fs.rmdirSync(dirPath);
  } catch (err) {
    // Ignore non-empty, missing, or locked/read-only parent directories.
    if (!err || !['ENOTEMPTY', 'EEXIST', 'ENOENT', 'EACCES', 'EPERM', 'EBUSY'].includes(err.code)) {
      throw err;
    }
  }
}

/**
 * Scan and optionally prune stale artifacts under a Cargo `target` directory.
 * @param {object} options
 * @param {string} options.targetDir
 * @param {number} [options.days]
 * @param {boolean} [options.dryRun]
 * @param {boolean} [options.requireExists]
 * @param {number} [options.nowMs]
 * @param {number} [options.unmanagedWarnBytes]
 */
export function pruneTarget({
  targetDir,
  days = DEFAULT_DAYS,
  dryRun = false,
  requireExists = false,
  nowMs = Date.now(),
  unmanagedWarnBytes = DEFAULT_UNMANAGED_WARN_BYTES,
}) {
  const resolved = path.resolve(targetDir);
  if (path.dirname(resolved) === resolved) {
    throw new Error(`refusing to prune filesystem root "${resolved}"`);
  }

  let rootStat;
  try {
    rootStat = fs.statSync(resolved);
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      if (requireExists) {
        throw new Error(`target directory does not exist: ${resolved}`);
      }
      return {
        exists: false,
        targetDir: resolved,
        days,
        dryRun,
        cutoffMs: nowMs - days * MS_PER_DAY,
        removedCount: 0,
        removedBytes: 0,
        byCategory: {
          buildHashes: 0,
          incremental: 0,
          legacyDeps: 0,
          legacyBuild: 0,
        },
        remainingBytes: 0,
        unmanagedDirs: [],
        removedPaths: [],
        failedRemovals: [],
        skippedActiveCount: 0,
      };
    }
    throw err;
  }

  if (!rootStat.isDirectory()) {
    throw new Error(`target path is not a directory: ${resolved}`);
  }
  if (!isCargoTargetRoot(resolved)) {
    throw new Error(
      `refusing to prune "${resolved}": missing Cargo marker (Cargo CACHEDIR.TAG or .rustc_info.json)`,
    );
  }

  const cutoffMs = nowMs - days * MS_PER_DAY;
  const profileDirs = [];
  const unmanagedDirs = [];

  for (const entry of readdirSafe(resolved)) {
    if (entry.isSymbolicLink() || !entry.isDirectory()) continue;
    const childPath = path.join(resolved, entry.name);

    // Known non-profile Cargo top-level dirs come first so a stray lock inside target/tmp is
    // never mistaken for a profile directory.
    if (KNOWN_CARGO_TOP_DIRS.has(entry.name) || entry.name.startsWith('flycheck')) {
      continue;
    }

    // A nested standalone CARGO_TARGET_DIR (e.g. target/th) carries `.rustc_info.json` at its
    // root, unlike a cross-target triple dir (e.g. target/wasm32-unknown-unknown), which in
    // Cargo 1.100+ has CACHEDIR.TAG without `.rustc_info.json`.
    if (hasRustcInfo(childPath)) {
      const { bytes } = measureTree(childPath);
      if (bytes >= unmanagedWarnBytes) {
        unmanagedDirs.push({ name: entry.name, path: childPath, bytes });
      }
      continue;
    }

    if (isProfileDir(childPath)) {
      profileDirs.push(childPath);
      continue;
    }

    // Cross-target triple directories (e.g. wasm32-unknown-unknown/{debug,wasm-release}).
    const nestedProfiles = [];
    for (const sub of readdirSafe(childPath)) {
      if (sub.isSymbolicLink() || !sub.isDirectory()) continue;
      const subPath = path.join(childPath, sub.name);
      if (!hasRustcInfo(subPath) && isProfileDir(subPath)) {
        nestedProfiles.push(subPath);
      }
    }

    if (nestedProfiles.length > 0) {
      profileDirs.push(...nestedProfiles);
    } else {
      const { bytes } = measureTree(childPath);
      if (bytes >= unmanagedWarnBytes) {
        unmanagedDirs.push({ name: entry.name, path: childPath, bytes });
      }
    }
  }

  const planned = [];
  const plannedParents = [];
  const plannedSet = new Set();

  const planRemoval = (category, entryPath) => {
    planned.push({ category, path: entryPath });
    plannedSet.add(entryPath);
  };

  for (const profileDir of profileDirs) {
    let hasNewLayoutBuild = false;

    // 1. Cargo 1.100+ `build/<pkg>/<16-hex>` and legacy `build/<pkg>-<16-hex>`.
    const buildDir = path.join(profileDir, 'build');
    const buildStat = lstatSafe(buildDir);
    if (buildStat?.isDirectory() && !buildStat.isSymbolicLink()) {
      for (const pkgEntry of readdirSafe(buildDir)) {
        if (pkgEntry.isSymbolicLink() || !pkgEntry.isDirectory()) continue;
        const pkgPath = path.join(buildDir, pkgEntry.name);
        const children = readdirSafe(pkgPath);
        const hashChildren = children.filter(
          (c) => !c.isSymbolicLink() && c.isDirectory() && HASH_DIR_RE.test(c.name),
        );

        if (hashChildren.length > 0) {
          hasNewLayoutBuild = true;
          let removedHashCount = 0;
          for (const hashEntry of hashChildren) {
            const hashPath = path.join(pkgPath, hashEntry.name);
            const { lastUsedMs } = measureTree(hashPath);
            if (isStale(lastUsedMs, cutoffMs, days)) {
              planRemoval('buildHashes', hashPath);
              removedHashCount++;
            }
          }
          if (removedHashCount === children.length) {
            plannedParents.push(pkgPath);
          }
        } else if (LEGACY_HASHED_DIR_RE.test(pkgEntry.name)) {
          const { lastUsedMs } = measureTree(pkgPath);
          if (isStale(lastUsedMs, cutoffMs, days)) {
            planRemoval('legacyBuild', pkgPath);
          }
        } else if (children.length === 0) {
          const pkgStat = lstatSafe(pkgPath);
          if (pkgStat && isStale(Number(pkgStat.mtimeMs), cutoffMs, days)) {
            plannedParents.push(pkgPath);
          }
        }
      }
    }

    // 2. Incremental compilation session directories (`incremental/<crate>-<hash>/`).
    const incDir = path.join(profileDir, 'incremental');
    const incStat = lstatSafe(incDir);
    if (incStat?.isDirectory() && !incStat.isSymbolicLink()) {
      for (const sessEntry of readdirSafe(incDir)) {
        if (sessEntry.isSymbolicLink() || !sessEntry.isDirectory()) continue;
        const sessPath = path.join(incDir, sessEntry.name);
        const { lastUsedMs } = measureTree(sessPath);
        if (isStale(lastUsedMs, cutoffMs, days)) {
          planRemoval('incremental', sessPath);
        }
      }
    }

    // 3. Legacy `deps/` and `.fingerprint/` entries (orphaned after Cargo 1.100 layout switch,
    //    or aged entries on older layouts).
    for (const legacyDirName of ['deps', '.fingerprint']) {
      const legacyDir = path.join(profileDir, legacyDirName);
      const legacyStat = lstatSafe(legacyDir);
      if (!legacyStat?.isDirectory() || legacyStat.isSymbolicLink()) continue;

      const entries = readdirSafe(legacyDir);
      let removedHere = 0;
      for (const entry of entries) {
        if (entry.isSymbolicLink()) continue;
        const entryPath = path.join(legacyDir, entry.name);
        const { lastUsedMs } = measureTree(entryPath);
        if (isStale(lastUsedMs, cutoffMs, days)) {
          planRemoval('legacyDeps', entryPath);
          removedHere++;
        }
      }
      if (hasNewLayoutBuild && removedHere === entries.length) {
        plannedParents.push(legacyDir);
      }
    }
  }

  // Measure surviving files first so hard-linked binaries (such as target/debug/quire linked
  // into debug/build/quire-cli/<hash>/out/quire) are not counted as freed disk space while the
  // surviving link still keeps the inode allocated.
  const keptInodes = new Set();
  const projectedRemaining = measureTree(resolved, keptInodes, plannedSet);

  const byCategory = {
    buildHashes: 0,
    incremental: 0,
    legacyDeps: 0,
    legacyBuild: 0,
  };
  const freedInodes = new Set(keptInodes);
  const removedPaths = [];
  const failedRemovals = [];
  let removedBytes = 0;
  let skippedActiveCount = 0;

  for (const item of planned) {
    // Re-check staleness immediately before deleting to avoid racing with a build that refreshed
    // this artifact after the initial scan.
    const itemInodes = new Set();
    const current = measureTree(item.path, itemInodes, null, freedInodes);
    if (!dryRun && !isStale(current.lastUsedMs, cutoffMs, days)) {
      skippedActiveCount++;
      continue;
    }

    const errMsg = removeEntrySafe(item.path, dryRun);
    if (errMsg !== null) {
      failedRemovals.push({ path: item.path, error: errMsg });
      continue;
    }

    for (const key of itemInodes) freedInodes.add(key);
    removedPaths.push(item.path);
    byCategory[item.category] += current.bytes;
    removedBytes += current.bytes;
  }

  for (const parentDir of plannedParents) {
    removeIfEmptyDir(parentDir, dryRun);
  }

  const remainingBytes =
    dryRun || (failedRemovals.length === 0 && skippedActiveCount === 0)
      ? projectedRemaining.bytes
      : measureTree(resolved).bytes;

  unmanagedDirs.sort((a, b) => b.bytes - a.bytes);

  return {
    exists: true,
    targetDir: resolved,
    days,
    dryRun,
    cutoffMs,
    removedCount: removedPaths.length,
    removedBytes,
    byCategory,
    remainingBytes,
    unmanagedDirs,
    removedPaths,
    failedRemovals,
    skippedActiveCount,
  };
}

function formatBreakdown(byCategory) {
  const labels = [
    ['buildHashes', 'build hashes'],
    ['incremental', 'incremental'],
    ['legacyDeps', 'legacy deps/fingerprints'],
    ['legacyBuild', 'legacy build scripts'],
  ];
  return labels
    .filter(([key]) => byCategory[key] > 0)
    .map(([key, label]) => `${label}: ${formatBytes(byCategory[key])}`)
    .join(', ');
}

function main() {
  let opts;
  try {
    opts = parseArgs(process.argv.slice(2));
  } catch (err) {
    console.error(`[prune-target] error: ${err instanceof Error ? err.message : String(err)}\n\n${USAGE}`);
    process.exit(2);
  }
  if (opts.help) {
    console.log(USAGE);
    return;
  }

  let result;
  try {
    result = pruneTarget({
      targetDir: opts.targetDir,
      days: opts.days,
      dryRun: opts.dryRun,
      requireExists: opts.explicitTargetDir,
    });
  } catch (err) {
    console.error(`[prune-target] error: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }

  if (!result.exists) {
    log(`target directory does not exist: ${result.targetDir}`);
    return;
  }

  const cutoffLabel = result.days === 0 ? 'all prunable caches' : `>${result.days} days`;
  log(`${result.targetDir} (cutoff: ${cutoffLabel})`);

  if (result.removedCount === 0 && result.failedRemovals.length === 0) {
    log(`nothing to prune (current size: ${formatBytes(result.remainingBytes)})`);
  } else {
    const verb = result.dryRun ? 'would remove' : 'removed';
    const breakdown = formatBreakdown(result.byCategory);
    const detail = breakdown ? ` (${breakdown})` : '';
    log(`${verb} ${formatBytes(result.removedBytes)} across ${result.removedCount} entries${detail}`);
    const suffix = result.dryRun ? ' (dry run; nothing deleted)' : '';
    log(`remaining size: ${formatBytes(result.remainingBytes)}${suffix}`);
  }

  if (result.skippedActiveCount > 0) {
    log(`skipped ${result.skippedActiveCount} entries refreshed during scan`);
  }

  for (const dir of result.unmanagedDirs) {
    log(
      `note: unmanaged directory ${path.basename(result.targetDir)}/${dir.name} (${formatBytes(dir.bytes)}) was left untouched; remove manually or run \`cargo clean\``,
    );
  }

  if (result.remainingBytes >= DEFAULT_REMAINING_WARN_BYTES) {
    log(
      `warning: target/ is still ${formatBytes(result.remainingBytes)}; consider a shorter --days window or \`cargo clean\``,
    );
  }

  if (result.failedRemovals.length > 0) {
    for (const fail of result.failedRemovals) {
      console.error(`[prune-target] failed to remove ${fail.path}: ${fail.error}`);
    }
    process.exit(1);
  }
}

function isExecutedDirectly() {
  if (!process.argv[1]) return false;
  try {
    return fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
  }
}

if (isExecutedDirectly()) {
  main();
}
