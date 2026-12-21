/** ISO CalVer of this build (`YYYY.MM.DD[.N]`), from the workspace `Cargo.toml`. */
export const APP_VERSION: string = __QUIRE_VERSION__;

/**
 * Parses an ISO CalVer string (`YYYY.MM.DD` or `YYYY.MM.DD.N` same-day hotfix, `N >= 2`) into a
 * comparable numeric tuple `[Y, M, D, N]` (`N = 0` without a hotfix). Returns `null` if malformed.
 */
export function parseCalVer(version: string): [number, number, number, number] | null {
  const match = /^(\d{4})\.(\d{2})\.(\d{2})(?:\.([1-9]\d*))?$/.exec(version.trim());
  if (!match) return null;
  const [y, m, d] = match.slice(1, 4).map(Number);
  const h = match[4] === undefined ? 0 : Number(match[4]);
  if (y < 2024 || y > 2099 || m < 1 || m > 12 || d < 1 || d > 31) return null;
  if (match[4] !== undefined && h < 2) return null;
  return [y, m, d, h];
}

/**
 * Returns `-1` if `a < b`, `0` if `a == b`, `1` if `a > b`.
 */
export function compareCalVer(a: string, b: string): -1 | 0 | 1 {
  const pa = parseCalVer(a);
  const pb = parseCalVer(b);
  if (!pa || !pb) {
    return a === b ? 0 : a < b ? -1 : 1;
  }
  for (let i = 0; i < 4; i++) {
    if (pa[i] !== pb[i]) {
      return pa[i] < pb[i] ? -1 : 1;
    }
  }
  return 0;
}

export const RELEASE_ASSET_KEYS = [
  'linux_x86_64',
  'macos_arm64',
  'macos_x86_64',
  'windows_x86_64',
] as const;

export type ReleaseAssetKey = (typeof RELEASE_ASSET_KEYS)[number];

export interface ReleaseAsset {
  filename: string;
  url: string;
  sha256: string;
}

export interface ReleaseManifest {
  version: string;
  published_at?: string;
  release_url?: string;
  notes?: string;
  assets?: Partial<Record<ReleaseAssetKey, ReleaseAsset>>;
}

/** GitHub repository URL, from `repository` in `Cargo.toml`. */
export const QUIRE_GITHUB_REPO_URL: string = __QUIRE_REPO_URL__;

/** Public Quire website origin, from `homepage` in `Cargo.toml`. */
export const QUIRE_SITE_URL: string = __QUIRE_SITE_URL__;

/** The public site's manifest, which the native Studio reads on an explicit update check. */
export const DEFAULT_RELEASE_MANIFEST_URL = `${QUIRE_SITE_URL}/release.json`;

const SHA256_HEX = /^[0-9a-f]{64}$/i;
const MAX_ASSET_FILENAME_LEN = 200;

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function parseOrigin(raw: string): URL | null {
  try {
    return new URL(raw);
  } catch {
    return null;
  }
}

/**
 * Validates that a manifest link uses HTTPS without credentials and points only to the official
 * Quire repository's GitHub Releases path or the official Quire site origin (`bookbinder.party`).
 */
export function isAllowedReleaseUrl(raw: unknown): raw is string {
  if (typeof raw !== 'string') return false;
  const trimmed = raw.trim();
  if (!trimmed) return false;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return false;
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password) return false;
  const repo = parseOrigin(QUIRE_GITHUB_REPO_URL);
  if (repo && parsed.origin === repo.origin) {
    const repoPath = repo.pathname.replace(/\/+$/, '');
    const releasesPath = `${repoPath}/releases`;
    return parsed.pathname === releasesPath || parsed.pathname.startsWith(`${releasesPath}/`);
  }
  const site = parseOrigin(QUIRE_SITE_URL);
  if (site && parsed.origin === site.origin) {
    return true;
  }
  return false;
}

function parseReleaseFilename(raw: unknown): string | null {
  if (typeof raw !== 'string') return null;
  const name = raw.trim();
  if (!name || name.length > MAX_ASSET_FILENAME_LEN) return null;
  if (name === '.' || name === '..' || name.includes('..') || name.includes('/') || name.includes('\\')) {
    return null;
  }
  for (let i = 0; i < name.length; i += 1) {
    const code = name.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return null;
  }
  return name;
}

function parseReleaseAsset(raw: unknown): ReleaseAsset | null {
  if (!isPlainRecord(raw)) return null;
  const filename = parseReleaseFilename(raw.filename);
  if (!filename || !isAllowedReleaseUrl(raw.url)) return null;
  let sha256 = '';
  if (raw.sha256 !== undefined && raw.sha256 !== null) {
    if (typeof raw.sha256 !== 'string') return null;
    const trimmed = raw.sha256.trim();
    if (trimmed !== '') {
      if (!SHA256_HEX.test(trimmed)) return null;
      sha256 = trimmed.toLowerCase();
    }
  }
  return { filename, url: raw.url.trim(), sha256 };
}

/**
 * Validates and normalizes an untrusted `release.json` payload. Throws if `version` is missing or
 * invalid CalVer; discards malformed optional fields and disallowed asset URLs cleanly so callers
 * fall back to the official releases page.
 */
export function parseReleaseManifest(raw: unknown): ReleaseManifest {
  if (!isPlainRecord(raw) || typeof raw.version !== 'string' || !parseCalVer(raw.version)) {
    throw new Error('Invalid release.json manifest');
  }
  const manifest: ReleaseManifest = { version: raw.version.trim() };
  if (typeof raw.published_at === 'string' && raw.published_at.trim()) {
    manifest.published_at = raw.published_at.trim();
  }
  if (typeof raw.notes === 'string' && raw.notes.trim()) {
    manifest.notes = raw.notes.trim();
  }
  if (isAllowedReleaseUrl(raw.release_url)) {
    manifest.release_url = raw.release_url.trim();
  }
  if (isPlainRecord(raw.assets)) {
    const assets: Partial<Record<ReleaseAssetKey, ReleaseAsset>> = {};
    for (const key of RELEASE_ASSET_KEYS) {
      const parsed = parseReleaseAsset(raw.assets[key]);
      if (parsed) assets[key] = parsed;
    }
    manifest.assets = assets;
  }
  return manifest;
}

export type GithubIssueRuntime = 'Browser (WASM)' | 'Local Native' | 'CLI / MCP';

export interface GithubIssuePrefill {
  /** Issue form filename under `.github/ISSUE_TEMPLATE/` (defaults to `bug_report.yml`). */
  template?: string;
  version?: string;
  runtime?: GithubIssueRuntime;
  environment?: string;
  diagnostics?: string;
}

/** Safe URL ceiling for GitHub issue links (GitHub edge rejects URLs near 8 KiB). */
export const MAX_GITHUB_ISSUE_URL_LEN = 6_000;

export const GITHUB_DIAGNOSTICS_TRUNCATED_NOTE =
  '\n... (trimmed to fit URL limit; use Copy Report or Save Report in Studio Settings for the full log)';

export interface BuiltGithubIssueUrl {
  url: string;
  truncated: boolean;
}

export function buildGithubIssueUrl(
  repoUrl = QUIRE_GITHUB_REPO_URL,
  prefill?: GithubIssuePrefill,
  maxUrlLen = MAX_GITHUB_ISSUE_URL_LEN,
): BuiltGithubIssueUrl {
  const base = repoUrl.replace(/\/+$/, '');
  if (!prefill) {
    return { url: `${base}/issues/new/choose`, truncated: false };
  }

  const fixedParams = new URLSearchParams();
  fixedParams.set('template', prefill.template ?? 'bug_report.yml');
  if (prefill.version?.trim()) fixedParams.set('version', prefill.version.trim());
  if (prefill.runtime) fixedParams.set('runtime', prefill.runtime);
  if (prefill.environment?.trim()) {
    fixedParams.set('environment', prefill.environment.trim().slice(0, 240));
  }

  const withDiagnostics = (diag?: string): string => {
    const params = new URLSearchParams(fixedParams);
    if (diag) params.set('diagnostics', diag);
    return `${base}/issues/new?${params.toString()}`;
  };

  const rawDiag = prefill.diagnostics?.trim();
  if (!rawDiag) {
    return { url: withDiagnostics(), truncated: false };
  }

  const fullUrl = withDiagnostics(rawDiag);
  if (fullUrl.length <= maxUrlLen) {
    return { url: fullUrl, truncated: false };
  }

  const baseOnlyUrl = withDiagnostics();
  if (baseOnlyUrl.length >= maxUrlLen) {
    return { url: baseOnlyUrl, truncated: true };
  }

  const note = GITHUB_DIAGNOSTICS_TRUNCATED_NOTE;
  if (withDiagnostics(note.trimStart()).length > maxUrlLen) {
    return { url: baseOnlyUrl, truncated: true };
  }

  let lo = 0;
  let hi = rawDiag.length;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (withDiagnostics(`${rawDiag.slice(0, mid)}${note}`).length <= maxUrlLen) {
      lo = mid;
    } else {
      hi = mid - 1;
    }
  }

  let cut = lo;
  // Never split a UTF-16 surrogate pair.
  if (cut > 0 && cut < rawDiag.length) {
    const code = rawDiag.charCodeAt(cut - 1);
    if (code >= 0xd800 && code <= 0xdbff) cut -= 1;
  }
  const lastNewline = rawDiag.lastIndexOf('\n', cut);
  if (lastNewline > Math.floor(cut * 0.75)) {
    cut = lastNewline;
  }

  const trimmed = rawDiag.slice(0, cut).trimEnd();
  return {
    url: withDiagnostics(trimmed ? `${trimmed}${note}` : note.trimStart()),
    truncated: true,
  };
}

/** An update check gives up after this long, so a stalled connection never leaves it spinning. */
export const RELEASE_MANIFEST_TIMEOUT_MS = 10_000;

/**
 * Reads the release manifest at `url`. Rejects on a network error, a timeout, an HTTP error, or a
 * body that is not a manifest with a CalVer `version`.
 */
export async function fetchReleaseManifest(
  url = DEFAULT_RELEASE_MANIFEST_URL,
): Promise<ReleaseManifest> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), RELEASE_MANIFEST_TIMEOUT_MS);
  try {
    const resp = await fetch(url, { cache: 'no-store', signal: controller.signal });
    if (!resp.ok) {
      throw new Error(`HTTP ${resp.status}`);
    }
    const data: unknown = await resp.json();
    return parseReleaseManifest(data);
  } finally {
    clearTimeout(timer);
  }
}
