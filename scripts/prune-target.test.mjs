import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, it } from 'node:test';
import { formatBytes, parseArgs, pruneTarget } from './prune-target.mjs';

const MS_PER_DAY = 86_400_000;
const NOW_MS = Date.UTC(2026, 11, 15, 18, 0, 0);
const OLD_MS = NOW_MS - 10 * MS_PER_DAY;
const FRESH_MS = NOW_MS - 1 * MS_PER_DAY;

const tempDirs = [];

function makeTempDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'quire-prune-target-'));
  tempDirs.push(dir);
  return dir;
}

function writeFileAt(filePath, sizeBytes, mtimeMs, atimeMs = mtimeMs) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, Buffer.alloc(sizeBytes, 0x61));
  fs.utimesSync(filePath, atimeMs / 1000, mtimeMs / 1000);
}

function setDirMtime(dirPath, mtimeMs) {
  const t = mtimeMs / 1000;
  fs.utimesSync(dirPath, t, t);
}

function initCargoTarget(dir, { withRustcInfo = false } = {}) {
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(
    path.join(dir, 'CACHEDIR.TAG'),
    'Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n',
  );
  if (withRustcInfo) {
    fs.writeFileSync(path.join(dir, '.rustc_info.json'), '{"rustflags":[]}\n');
  }
}

function initProfile(profileDir) {
  fs.mkdirSync(profileDir, { recursive: true });
  fs.writeFileSync(path.join(profileDir, '.cargo-lock'), '');
}

afterEach(() => {
  while (tempDirs.length > 0) {
    fs.rmSync(tempDirs.pop(), { recursive: true, force: true });
  }
});

describe('parseArgs', () => {
  it('parses defaults, flags, and CARGO_TARGET_DIR', () => {
    const fromEnv = parseArgs([], { CARGO_TARGET_DIR: '/tmp/custom-target' });
    assert.equal(fromEnv.days, 7);
    assert.equal(fromEnv.dryRun, false);
    assert.equal(fromEnv.explicitTargetDir, false);
    assert.equal(fromEnv.targetDir, path.resolve('/tmp/custom-target'));

    const explicit = parseArgs(['--days', '3', '--dry-run', '--target-dir=/tmp/other'], {});
    assert.equal(explicit.days, 3);
    assert.equal(explicit.dryRun, true);
    assert.equal(explicit.explicitTargetDir, true);
    assert.equal(explicit.targetDir, path.resolve('/tmp/other'));
  });

  it('rejects malformed --days, flag-like --target-dir values, and unknown arguments', () => {
    for (const argv of [
      ['--days'],
      ['--days', '-1'],
      ['--days', '7d'],
      ['--days', '--dry-run'],
      ['--target-dir'],
      ['--target-dir', '--dry-run'],
      ['--target-dir='],
      ['--bogus'],
      ['extra'],
    ]) {
      assert.throws(() => parseArgs(argv, {}), (err) => err?.code === 'USAGE');
    }
  });
});

describe('pruneTarget safety guards', () => {
  it('refuses filesystem root, non-Cargo dirs, non-Cargo CACHEDIR.TAG, and missing explicit target dirs', () => {
    const fsRoot = path.parse(process.cwd()).root;
    assert.throws(
      () => pruneTarget({ targetDir: fsRoot, days: 7, nowMs: NOW_MS }),
      /filesystem root/,
    );

    const plainDir = makeTempDir();
    writeFileAt(path.join(plainDir, 'important.txt'), 64, OLD_MS);
    assert.throws(
      () => pruneTarget({ targetDir: plainDir, days: 7, nowMs: NOW_MS }),
      /missing Cargo marker/,
    );
    assert.equal(fs.existsSync(path.join(plainDir, 'important.txt')), true);

    const resticDir = makeTempDir();
    fs.writeFileSync(
      path.join(resticDir, 'CACHEDIR.TAG'),
      'Signature: 8a477f597d28d172789f06886806bc55\n# Created by restic\n',
    );
    assert.throws(
      () => pruneTarget({ targetDir: resticDir, days: 7, nowMs: NOW_MS }),
      /missing Cargo marker/,
    );

    const missing = path.join(makeTempDir(), 'does-not-exist');
    const defaultMissing = pruneTarget({ targetDir: missing, days: 7, nowMs: NOW_MS });
    assert.equal(defaultMissing.exists, false);
    assert.equal(defaultMissing.removedCount, 0);

    assert.throws(
      () => pruneTarget({ targetDir: missing, days: 7, requireExists: true, nowMs: NOW_MS }),
      /does not exist/,
    );
  });

  it('never treats unmanaged dirs with deps/build or target/tmp as Cargo profiles', () => {
    const target = path.join(makeTempDir(), 'target');
    initCargoTarget(target, { withRustcInfo: true });

    // Unmanaged folder with a `deps/` child (e.g. target/elixir-qa/deps/mylib/notes.txt), no Cargo lock.
    const unmanagedNote = path.join(target, 'elixir-qa/deps/mylib/notes.txt');
    writeFileAt(unmanagedNote, 2048, OLD_MS);
    setDirMtime(path.dirname(unmanagedNote), OLD_MS);
    setDirMtime(path.join(target, 'elixir-qa/deps'), OLD_MS);
    setDirMtime(path.join(target, 'elixir-qa'), OLD_MS);

    // Known non-profile dir `target/tmp` even if it contains a stray `.cargo-lock` and old `deps/`.
    initProfile(path.join(target, 'tmp'));
    const tmpArtifact = path.join(target, 'tmp/deps/scratch.bin');
    writeFileAt(tmpArtifact, 1024, OLD_MS);

    const res = pruneTarget({
      targetDir: target,
      days: 7,
      dryRun: false,
      nowMs: NOW_MS,
      unmanagedWarnBytes: 1024,
    });
    assert.equal(res.removedCount, 0);
    assert.equal(fs.existsSync(unmanagedNote), true);
    assert.equal(fs.existsSync(tmpArtifact), true);
    assert.deepEqual(
      res.unmanagedDirs.map((d) => d.name),
      ['elixir-qa'],
    );
  });
});

describe('pruneTarget pruning invariants', () => {
  it('keeps artifacts reused via atime (Cargo Fresh builds), prunes unused ones, and accounts for hard links', () => {
    const target = path.join(makeTempDir(), 'target');
    initCargoTarget(target, { withRustcInfo: true });
    initProfile(path.join(target, 'debug'));

    // Truly unused hash dir (both mtime and atime are old) -> must be removed.
    const unusedHash = path.join(target, 'debug/build/quire-core/0123456789abcdef');
    writeFileAt(path.join(unusedHash, 'out/quire_core-0123456789abcdef'), 4096, OLD_MS, OLD_MS);
    writeFileAt(path.join(unusedHash, 'fingerprint/invoked.timestamp'), 48, OLD_MS, OLD_MS);
    setDirMtime(path.join(unusedHash, 'out'), OLD_MS);
    setDirMtime(path.join(unusedHash, 'fingerprint'), OLD_MS);
    setDirMtime(unusedHash, OLD_MS);

    // Reused dependency hash: mtime is old on every file and dir, but Cargo `Fresh` read
    // fingerprint/lib.json recently (fresh atime) -> must survive.
    const reusedHash = path.join(target, 'debug/build/typst-library/fedcba9876543210');
    writeFileAt(path.join(reusedHash, 'out/libtypst_library.rlib'), 2048, OLD_MS, OLD_MS);
    writeFileAt(path.join(reusedHash, 'fingerprint/lib-typst_library.json'), 48, OLD_MS, FRESH_MS);
    setDirMtime(path.join(reusedHash, 'out'), OLD_MS);
    setDirMtime(path.join(reusedHash, 'fingerprint'), OLD_MS);
    setDirMtime(reusedHash, OLD_MS);

    // Package with ONLY stale hashes -> package dir itself is removed once empty.
    const allStalePkg = path.join(target, 'debug/build/deleted-crate/aaaaaaaaaaaaaaaa');
    writeFileAt(path.join(allStalePkg, 'out/lib.rlib'), 1024, OLD_MS, OLD_MS);
    setDirMtime(path.join(allStalePkg, 'out'), OLD_MS);
    setDirMtime(allStalePkg, OLD_MS);

    // Top-level binary hard-linked from a stale build hash -> top-level binary stays, and
    // unlinking the stale build copy must report 0 freed bytes while target/debug/quire lives.
    const linkedHash = path.join(target, 'debug/build/quire-cli/bbbbbbbbbbbbbbbb');
    const linkedOut = path.join(linkedHash, 'out/quire');
    writeFileAt(linkedOut, 512, OLD_MS, OLD_MS);
    setDirMtime(path.dirname(linkedOut), OLD_MS);
    setDirMtime(linkedHash, OLD_MS);
    const topBin = path.join(target, 'debug/quire');
    fs.linkSync(linkedOut, topBin);

    // Dry run must leave everything on disk and preserve regular files' atime (idempotent).
    const dry = pruneTarget({ targetDir: target, days: 7, dryRun: true, nowMs: NOW_MS });
    assert.equal(dry.removedCount, 3);
    assert.equal(dry.byCategory.buildHashes, 4096 + 48 + 1024);
    assert.equal(fs.existsSync(unusedHash), true);
    assert.equal(fs.existsSync(reusedHash), true);
    assert.equal(fs.existsSync(allStalePkg), true);

    // Real run matches dry-run math exactly and keeps reusedHash + topBin.
    const live = pruneTarget({ targetDir: target, days: 7, dryRun: false, nowMs: NOW_MS });
    assert.equal(live.removedCount, 3);
    assert.equal(live.removedBytes, dry.removedBytes);
    assert.equal(live.remainingBytes, dry.remainingBytes);
    assert.equal(live.failedRemovals.length, 0);
    assert.equal(fs.existsSync(unusedHash), false);
    assert.equal(fs.existsSync(path.dirname(allStalePkg)), false);
    assert.equal(fs.existsSync(reusedHash), true);
    assert.equal(fs.existsSync(topBin), true);
  });

  it('prunes stale cross-target, legacy deps/.fingerprint/build, and incremental entries while keeping fresh ones', () => {
    const target = path.join(makeTempDir(), 'target');
    initCargoTarget(target, { withRustcInfo: true });

    // Cargo 1.100+ writes CACHEDIR.TAG (without .rustc_info.json) inside cross-target triple dirs.
    initCargoTarget(path.join(target, 'wasm32-unknown-unknown'));
    initProfile(path.join(target, 'wasm32-unknown-unknown/wasm-release'));
    initProfile(path.join(target, 'release'));
    initProfile(path.join(target, 'debug'));

    const activeWasm = path.join(target, 'wasm32-unknown-unknown/wasm-release/build/quire-wasm/1111222233334444');
    writeFileAt(path.join(activeWasm, 'out/quire_wasm.wasm'), 1000, FRESH_MS);

    const staleDep = path.join(target, 'wasm32-unknown-unknown/wasm-release/deps/libold-1234.rlib');
    writeFileAt(staleDep, 3000, OLD_MS);
    const staleFp = path.join(target, 'wasm32-unknown-unknown/wasm-release/.fingerprint/old-1234/dep-lib');
    writeFileAt(staleFp, 200, OLD_MS);
    setDirMtime(path.dirname(staleFp), OLD_MS);

    // Fresh legacy deps and legacy build script under release/ must survive age check.
    const freshDep = path.join(target, 'release/deps/libfresh-5678.rlib');
    writeFileAt(freshDep, 900, FRESH_MS);
    const staleLegacyScript = path.join(target, 'release/build/serde-0123456789abcdef/out/gen.rs');
    writeFileAt(staleLegacyScript, 500, OLD_MS);
    setDirMtime(path.dirname(staleLegacyScript), OLD_MS);
    setDirMtime(path.join(target, 'release/build/serde-0123456789abcdef'), OLD_MS);
    const freshLegacyScript = path.join(target, 'release/build/syn-fedcba9876543210/out/gen.rs');
    writeFileAt(freshLegacyScript, 600, FRESH_MS);

    const staleInc = path.join(target, 'debug/incremental/quire_core-oldsession/s-1/query.bin');
    writeFileAt(staleInc, 2500, OLD_MS);
    setDirMtime(path.dirname(staleInc), OLD_MS);
    setDirMtime(path.join(target, 'debug/incremental/quire_core-oldsession'), OLD_MS);
    const freshInc = path.join(target, 'debug/incremental/quire_core-freshsession/s-1/query.bin');
    writeFileAt(freshInc, 700, FRESH_MS);

    const res = pruneTarget({ targetDir: target, days: 7, dryRun: false, nowMs: NOW_MS });
    assert.equal(res.byCategory.legacyDeps, 3200);
    assert.equal(res.byCategory.legacyBuild, 500);
    assert.equal(res.byCategory.incremental, 2500);

    // Empty legacy deps/ and .fingerprint/ dirs are removed when new-layout build/ is present.
    assert.equal(fs.existsSync(path.join(target, 'wasm32-unknown-unknown/wasm-release/deps')), false);
    assert.equal(fs.existsSync(path.join(target, 'wasm32-unknown-unknown/wasm-release/.fingerprint')), false);
    assert.equal(fs.existsSync(activeWasm), true);

    // Fresh legacy entries and fresh incremental session must survive.
    assert.equal(fs.existsSync(freshDep), true);
    assert.equal(fs.existsSync(staleLegacyScript), false);
    assert.equal(fs.existsSync(freshLegacyScript), true);
    assert.equal(fs.existsSync(path.join(target, 'debug/incremental/quire_core-oldsession')), false);
    assert.equal(fs.existsSync(freshInc), true);
  });

  it('preserves nested CARGO_TARGET_DIRs and ignores aged symlinks without touching their targets', () => {
    const root = makeTempDir();
    const target = path.join(root, 'target');
    const outside = path.join(root, 'outside');
    initCargoTarget(target, { withRustcInfo: true });
    initProfile(path.join(target, 'debug'));

    // Nested standalone CARGO_TARGET_DIR (like `target/th`) carries `.rustc_info.json`.
    const nested = path.join(target, 'th');
    initCargoTarget(nested, { withRustcInfo: true });
    initProfile(path.join(nested, 'debug'));
    writeFileAt(path.join(nested, 'debug/build/th/abcdef0123456789/out/th'), 2048, OLD_MS);

    // Symlinks aged strictly older than the cutoff must never be followed or removed.
    writeFileAt(path.join(outside, 'secret.txt'), 128, OLD_MS);
    const buildPkgDir = path.join(target, 'debug/build/quire-core');
    fs.mkdirSync(buildPkgDir, { recursive: true });
    const buildLink = path.join(buildPkgDir, '0000000000000000');
    fs.symlinkSync(outside, buildLink, 'dir');
    const depsDir = path.join(target, 'debug/deps');
    fs.mkdirSync(depsDir, { recursive: true });
    const depLink = path.join(depsDir, 'linked.rlib');
    fs.symlinkSync(path.join(outside, 'secret.txt'), depLink, 'file');
    if (typeof fs.lutimesSync === 'function') {
      fs.lutimesSync(buildLink, OLD_MS / 1000, OLD_MS / 1000);
      fs.lutimesSync(depLink, OLD_MS / 1000, OLD_MS / 1000);
    }

    const res = pruneTarget({
      targetDir: target,
      days: 7,
      dryRun: false,
      nowMs: NOW_MS,
      unmanagedWarnBytes: 1024,
    });

    assert.equal(res.unmanagedDirs.length, 1);
    assert.equal(res.unmanagedDirs[0].name, 'th');
    assert.equal(fs.existsSync(path.join(nested, 'debug/build/th/abcdef0123456789/out/th')), true);
    assert.equal(fs.existsSync(path.join(outside, 'secret.txt')), true);
    assert.equal(fs.lstatSync(buildLink).isSymbolicLink(), true);
    assert.equal(fs.lstatSync(depLink).isSymbolicLink(), true);
  });

  it('continues pruning remaining entries and reports per-entry failures when one entry cannot be deleted', (t) => {
    if (process.platform === 'win32' || (typeof process.getuid === 'function' && process.getuid() === 0)) {
      t.skip('POSIX non-root chmod test');
      return;
    }

    const target = path.join(makeTempDir(), 'target');
    initCargoTarget(target, { withRustcInfo: true });
    initProfile(path.join(target, 'debug'));

    const lockedHash = path.join(target, 'debug/build/locked-crate/1111111111111111');
    const lockedInner = path.join(lockedHash, 'out/locked.rlib');
    writeFileAt(lockedInner, 1024, OLD_MS);
    setDirMtime(path.dirname(lockedInner), OLD_MS);
    setDirMtime(lockedHash, OLD_MS);

    const okHash = path.join(target, 'debug/build/ok-crate/2222222222222222');
    writeFileAt(path.join(okHash, 'out/ok.rlib'), 2048, OLD_MS);
    setDirMtime(path.join(okHash, 'out'), OLD_MS);
    setDirMtime(okHash, OLD_MS);

    // Make `lockedHash/out` read-only so unlinking `locked.rlib` fails with EACCES.
    fs.chmodSync(path.dirname(lockedInner), 0o555);
    try {
      const res = pruneTarget({ targetDir: target, days: 7, dryRun: false, nowMs: NOW_MS });
      assert.equal(res.removedCount, 1);
      assert.equal(res.removedBytes, 2048);
      assert.equal(res.failedRemovals.length, 1);
      assert.equal(res.failedRemovals[0].path, lockedHash);
      assert.equal(fs.existsSync(okHash), false);
      assert.equal(fs.existsSync(lockedInner), true);
      assert.ok(res.remainingBytes >= 1024);
    } finally {
      fs.chmodSync(path.dirname(lockedInner), 0o755);
    }
  });

  it('formats byte counts cleanly', () => {
    assert.equal(formatBytes(512), '512 B');
    assert.equal(formatBytes(2048), '2.0 KiB');
    assert.equal(formatBytes(5 * 1024 * 1024), '5.00 MiB');
    assert.equal(formatBytes(2 * 1024 ** 3), '2.00 GiB');
  });
});
