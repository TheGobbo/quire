#!/usr/bin/env node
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
console.log(`[quire-wasm] Building quire-wasm (${profile})...`);
run('cargo', [
  'build',
  '--manifest-path',
  path.join(repoRoot, 'Cargo.toml'),
  '--profile',
  profile,
  '--target',
  'wasm32-unknown-unknown',
  '-p',
  'quire-wasm',
]);

const wasmPath = path.join(
  repoRoot,
  'target',
  'wasm32-unknown-unknown',
  profile,
  'quire_wasm.wasm',
);
if (!fs.existsSync(wasmPath)) {
  console.error(`[quire-wasm] Expected WASM artifact not found at ${wasmPath}`);
  process.exit(1);
}

const checkBindgen = spawnSync('wasm-bindgen', ['--version'], { encoding: 'utf8' });
if (checkBindgen.status !== 0) {
  console.error(
    '[quire-wasm] `wasm-bindgen` CLI not found in PATH.\n' +
      'Install matching version with:\n' +
      '  cargo install wasm-bindgen-cli --version 0.2.130 --locked',
  );
  process.exit(1);
}
console.log(`[quire-wasm] Using ${checkBindgen.stdout.trim()}`);

fs.mkdirSync(outDir, { recursive: true });
run('wasm-bindgen', [
  '--target',
  'web',
  '--out-dir',
  outDir,
  '--out-name',
  'quire_wasm',
  wasmPath,
]);

// Remove wasm-bindgen's nested .gitignore so local inspection stays transparent; root .gitignore ignores src/wasm-pkg.
const innerIgnore = path.join(outDir, '.gitignore');
if (fs.existsSync(innerIgnore)) {
  fs.rmSync(innerIgnore);
}

const stat = fs.statSync(path.join(outDir, 'quire_wasm_bg.wasm'));
console.log(
  `[quire-wasm] Generated bindings in web/src/wasm-pkg (${(stat.size / 1_048_576).toFixed(2)} MiB raw wasm)`,
);
