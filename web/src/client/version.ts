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
  assets?: Partial<
    Record<'linux_x86_64' | 'macos_arm64' | 'macos_x86_64' | 'windows_x86_64', ReleaseAsset>
  >;
}

/** GitHub repository URL, from `repository` in `Cargo.toml`. */
export const QUIRE_GITHUB_REPO_URL: string = __QUIRE_REPO_URL__;

/** The public site's manifest, which the native Studio reads on an explicit update check. */
export const DEFAULT_RELEASE_MANIFEST_URL = `${__QUIRE_SITE_URL__}/release.json`;

export function githubIssuesUrl(repoUrl = QUIRE_GITHUB_REPO_URL): string {
  return `${repoUrl}/issues/new/choose`;
}

export async function fetchReleaseManifest(
  url = DEFAULT_RELEASE_MANIFEST_URL,
): Promise<ReleaseManifest> {
  const resp = await fetch(url, { cache: 'no-store' });
  if (!resp.ok) {
    throw new Error(`HTTP ${resp.status}`);
  }
  const data = (await resp.json()) as Partial<ReleaseManifest>;
  if (!data || typeof data.version !== 'string' || !parseCalVer(data.version)) {
    throw new Error('Invalid release.json manifest');
  }
  return data as ReleaseManifest;
}
