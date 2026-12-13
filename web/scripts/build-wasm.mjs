#!/usr/bin/env node
import crypto from 'node:crypto';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(webDir, '..');
const outDir = path.join(webDir, 'src', 'wasm-pkg');

function run(cmd, args, cwd = repoRoot) {
  const res = spawnSync(cmd, args, { cwd, stdio: 'inherit' });
  if (res.error) {
    console.error(`Failed to run ${cmd}: ${res.error.message}`);
    process.exit(1);
  }
  if (res.status !== 0) {
    process.exit(res.status ?? 1);
  }
}

const profile = process.env.QUIRE_WASM_PROFILE || 'wasm-release';
const skipOpt = process.env.QUIRE_WASM_SKIP_OPT === '1' || profile === 'dev';
const targetProfileDir = profile === 'dev' ? 'debug' : profile;
const isCi = Boolean(process.env.CI && !/^(?:0|false)$/i.test(process.env.CI.trim()));
const locked = isCi || process.env.QUIRE_CARGO_LOCKED === '1';
console.log(`[quire-wasm] Building quire-wasm (${profile})...`);
run('cargo', [
  'build',
  ...(locked ? ['--locked'] : []),
  '--manifest-path',
  path.join(repoRoot, 'Cargo.toml'),
  '--profile',
  profile,
  '--target',
  'wasm32-unknown-unknown',
  '-p',
  'quire-wasm',
]);

const targetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(process.env.CARGO_TARGET_DIR)
  : path.join(repoRoot, 'target');
const wasmPath = path.join(
  targetDir,
  'wasm32-unknown-unknown',
  targetProfileDir,
  'quire_wasm.wasm',
);
if (!fs.existsSync(wasmPath)) {
  console.error(`[quire-wasm] Expected WASM artifact not found at ${wasmPath}`);
  process.exit(1);
}

const checkBindgen = spawnSync('wasm-bindgen', ['--version'], { encoding: 'utf8' });
if (checkBindgen.status !== 0) {
  const lock = fs.readFileSync(path.join(repoRoot, 'Cargo.lock'), 'utf8');
  const wbgVer =
    /\[\[package\]\]\r?\nname = "wasm-bindgen"\r?\nversion = "([^"]+)"/.exec(lock)?.[1] ?? '<version>';
  console.error(
    '[quire-wasm] `wasm-bindgen` CLI not found in PATH.\n' +
      'Install matching version with:\n' +
      `  cargo install wasm-bindgen-cli --version ${wbgVer} --locked`,
  );
  process.exit(1);
}
console.log(`[quire-wasm] Using ${checkBindgen.stdout.trim()}`);

const requireWasmOpt = process.env.QUIRE_REQUIRE_WASM_OPT === '1';
if (requireWasmOpt && skipOpt) {
  console.error(
    '[quire-wasm] ERROR: QUIRE_REQUIRE_WASM_OPT=1 cannot be combined with QUIRE_WASM_SKIP_OPT=1 or QUIRE_WASM_PROFILE=dev.',
  );
  process.exit(1);
}
const checkWasmOpt = skipOpt
  ? { status: 1, stdout: '', stderr: '', error: undefined }
  : spawnSync('wasm-opt', ['--version'], { encoding: 'utf8' });
if (requireWasmOpt && checkWasmOpt.status !== 0) {
  const missing = checkWasmOpt.error?.code === 'ENOENT';
  const reason = missing
    ? '`wasm-opt` (Binaryen) was not found in PATH'
    : `\`wasm-opt --version\` failed (${checkWasmOpt.error?.message || checkWasmOpt.stderr?.trim() || `exit ${checkWasmOpt.status}`})`;
  console.error(`[quire-wasm] ERROR: ${reason}, and QUIRE_REQUIRE_WASM_OPT=1 is set.`);
  process.exit(1);
}

const bgWasmPath = path.join(outDir, 'quire_wasm_bg.wasm');
const jsPath = path.join(outDir, 'quire_wasm.js');
const dtsPath = path.join(outDir, 'quire_wasm.d.ts');
const stampPath = path.join(outDir, '.build-stamp.json');

// Skip repeating wasm-bindgen and wasm-opt (-Oz --converge, ~65s) when the compiled .wasm binary
// and toolchain versions are bit-identical to the previous build.
const rawWasmHash = crypto.createHash('sha256').update(fs.readFileSync(wasmPath)).digest('hex');
const expectedStamp = JSON.stringify({
  rawWasmHash,
  profile,
  skipOpt,
  wasmBindgen: checkBindgen.stdout.trim(),
  wasmOpt: checkWasmOpt.status === 0 ? checkWasmOpt.stdout.trim() : null,
});
const cacheHit =
  process.env.QUIRE_WASM_FORCE !== '1' &&
  fs.existsSync(stampPath) &&
  fs.existsSync(bgWasmPath) &&
  fs.existsSync(jsPath) &&
  fs.existsSync(dtsPath) &&
  fs.readFileSync(stampPath, 'utf8') === expectedStamp;

if (cacheHit) {
  console.log('[quire-wasm] Compiled WASM binary unchanged; reusing cached bindings and wasm-opt output.');
} else {
  fs.mkdirSync(outDir, { recursive: true });
  // wasm-bindgen names each `inline_js` snippet directory after a crate hash and never deletes the
  // previous one, so a hash change would leave an orphan beside the live directory.
  fs.rmSync(path.join(outDir, 'snippets'), { recursive: true, force: true });
  run('wasm-bindgen', [
    '--target',
    'web',
    '--out-dir',
    outDir,
    '--out-name',
    'quire_wasm',
    // The release profile keeps symbol names along with `target_features`; drop them here so the
    // module stays under the Pages limit even where wasm-opt is not installed.
    ...(profile === 'dev' ? [] : ['--remove-name-section']),
    wasmPath,
  ]);

  // Remove wasm-bindgen's nested .gitignore so local inspection stays transparent; root .gitignore ignores src/wasm-pkg.
  const innerIgnore = path.join(outDir, '.gitignore');
  if (fs.existsSync(innerIgnore)) {
    fs.rmSync(innerIgnore);
  }

  if (checkWasmOpt.status === 0) {
    const beforeBytes = fs.statSync(bgWasmPath).size;
    console.log(`[quire-wasm] Optimizing with ${checkWasmOpt.stdout.trim()} (-Oz --converge)...`);
    run('wasm-opt', [
      '-Oz',
      // Repeat the pass pipeline until the module stops shrinking.
      '--converge',
      '--strip-debug',
      '--strip-producers',
      // wasm-opt takes the enabled features from the module's `target_features` section, which
      // rustc writes and the `wasm-release` profile keeps. Neither a hand-kept `--enable-*` list
      // (misses new rustc defaults) nor `--all-features` (emits encodings browsers reject) is safe.
      '--strip-target-features',
      '-o',
      bgWasmPath,
      bgWasmPath,
    ]);
    const afterBytes = fs.statSync(bgWasmPath).size;
    console.log(
      `[quire-wasm] wasm-opt reduced raw wasm ${(beforeBytes / 1_048_576).toFixed(2)} MiB -> ${(afterBytes / 1_048_576).toFixed(2)} MiB`,
    );
  } else if (!skipOpt) {
    const missing = checkWasmOpt.error?.code === 'ENOENT';
    const reason = missing
      ? '`wasm-opt` (Binaryen) was not found in PATH'
      : `\`wasm-opt --version\` failed (${checkWasmOpt.error?.message || checkWasmOpt.stderr?.trim() || `exit ${checkWasmOpt.status}`})`;
    if (requireWasmOpt) {
      console.error(`[quire-wasm] ERROR: ${reason}, and QUIRE_REQUIRE_WASM_OPT=1 is set.`);
      process.exit(1);
    }
    console.log(
      `[quire-wasm] ${reason}; skipping -Oz optimization (Cloudflare Pages deploys install Binaryen).`,
    );
  }
  fs.writeFileSync(stampPath, expectedStamp);
}

// Cloudflare Pages rejects any file over 25 MiB. Fail with headroom, and warn before that.
const WARN_MIB = 24.0;
const FAIL_MIB = 24.5;
const mib = fs.statSync(bgWasmPath).size / 1_048_576;
console.log(
  `[quire-wasm] Generated bindings in web/src/wasm-pkg (${mib.toFixed(2)} MiB raw wasm; fails above ${FAIL_MIB.toFixed(2)} MiB)`,
);
if (!skipOpt && mib > FAIL_MIB) {
  console.error(
    `[quire-wasm] ERROR: raw wasm (${mib.toFixed(2)} MiB) is over the ${FAIL_MIB.toFixed(2)} MiB budget for Cloudflare Pages' 25 MiB per-file limit. Install binaryen (wasm-opt) or trim the bundle.`,
  );
  process.exit(1);
}
if (!skipOpt && mib > WARN_MIB) {
  console.warn(
    `[quire-wasm] WARNING: raw wasm (${mib.toFixed(2)} MiB) is over ${WARN_MIB.toFixed(2)} MiB and near the ${FAIL_MIB.toFixed(2)} MiB budget.`,
  );
}
