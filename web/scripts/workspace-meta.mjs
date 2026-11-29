// Workspace version, repository and site origin read from `Cargo.toml` (`[workspace.package]`).
// Used by the Vite and Vitest configs, the E2E suite, workflows and `scripts/release.mjs`.
//
// Cargo SemVer forbids leading zeros and a fourth part, so `Cargo.toml` stores `YYYY.M.D` and a
// same-day hotfix as `YYYY.M.D+N` (N >= 2). Tags, `/release.json` and the UI use ISO CalVer
// `YYYY.MM.DD` and `YYYY.MM.DD.N`.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

const CALVER = /^(\d{4})\.(\d{2})\.(\d{2})(?:\.([1-9]\d*))?$/;
const SEMVER = /^(\d{4})\.([1-9]\d?)\.([1-9]\d?)(?:\+([1-9]\d*))?$/;

/**
 * The numbers of a version match, or `null` when the date or hotfix number is out of range.
 * @param {RegExpExecArray | null} match
 * @returns {{ y: number, m: number, d: number, n: number | undefined } | null}
 */
function parts(match) {
  if (!match) return null;
  const [y, m, d] = match.slice(1, 4).map(Number);
  const n = match[4] === undefined ? undefined : Number(match[4]);
  const valid =
    y >= 1000 && m >= 1 && m <= 12 && d >= 1 && d <= 31 && (n === undefined || n >= 2);
  return valid ? { y, m, d, n } : null;
}

/**
 * `2026.12.01` -> `2026.12.1`, `2026.12.01.2` -> `2026.12.1+2`. Throws on anything else.
 * @param {string} calVer
 * @returns {string}
 */
export function calVerToSemVer(calVer) {
  const v = parts(CALVER.exec(calVer));
  if (!v) throw new Error(`"${calVer}" is not ISO CalVer YYYY.MM.DD or YYYY.MM.DD.N (N >= 2)`);
  return `${v.y}.${v.m}.${v.d}${v.n === undefined ? '' : `+${v.n}`}`;
}

/**
 * `2026.12.1` -> `2026.12.01`, `2026.12.1+2` -> `2026.12.01.2`. Throws on anything else.
 * @param {string} semVer
 * @returns {string}
 */
export function semVerToCalVer(semVer) {
  const v = parts(SEMVER.exec(semVer));
  if (!v) throw new Error(`"${semVer}" is not Cargo SemVer YYYY.M.D or YYYY.M.D+N (N >= 2)`);
  const pad = (/** @type {number} */ x) => String(x).padStart(2, '0');
  return `${v.y}.${pad(v.m)}.${pad(v.d)}${v.n === undefined ? '' : `.${v.n}`}`;
}

/**
 * The `key = "value"` pairs of one `[section]` of a TOML file. Enough for `[workspace.package]`.
 * @param {string} toml
 * @param {string} section
 * @returns {Record<string, string>}
 */
function tomlSection(toml, section) {
  /** @type {Record<string, string>} */
  const out = {};
  let inside = false;
  for (const line of toml.split(/\r?\n/)) {
    const header = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (header) {
      inside = header[1].trim() === section;
      continue;
    }
    const pair = inside && /^\s*([\w-]+)\s*=\s*"([^"]*)"\s*$/.exec(line);
    if (pair) out[pair[1]] = pair[2];
  }
  return out;
}

/**
 * The workspace version (as `cargoVersion` and ISO `calVer`), `repository` and `homepage`.
 * Types: `workspace-meta.d.mts`.
 * @param {string} [root]
 */
export function readWorkspaceMeta(root = repoRoot) {
  const pkg = tomlSection(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8'), 'workspace.package');
  for (const key of ['version', 'repository', 'homepage']) {
    if (!pkg[key]) throw new Error(`Cargo.toml [workspace.package] lacks "${key}"`);
  }
  return {
    cargoVersion: pkg.version,
    calVer: semVerToCalVer(pkg.version),
    repository: pkg.repository.replace(/\/+$/, ''),
    homepage: pkg.homepage.replace(/\/+$/, ''),
  };
}
