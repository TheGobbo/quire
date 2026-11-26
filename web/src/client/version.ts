/**
 * Parses a Quire CalVer string (`YYYY.MM.DD` or `YYYY.MM.DD.N` same-day hotfix)
 * into a comparable numeric tuple. Returns `null` if malformed.
 */
export function parseCalVer(version: string): [number, number, number, number] | null {
  const trimmed = version.trim().replace(/^v/i, '');
  const parts = trimmed.split('.');
  if (parts.length !== 3 && parts.length !== 4) return null;
  const nums = parts.map((p) => {
    if (!/^\d+$/.test(p)) return Number.NaN;
    return Number(p);
  });
  if (nums.some((n) => !Number.isFinite(n))) return null;
  const [y, m, d, h = 0] = nums;
  if (y < 2024 || y > 2099 || m < 1 || m > 12 || d < 1 || d > 31) return null;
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

export const DEFAULT_RELEASE_MANIFEST_URL = 'https://quire.magician.party/release.json';

/** Optional GitHub repository URL set via `VITE_GITHUB_REPO_URL` (e.g. `https://github.com/owner/quire`). */
export const QUIRE_GITHUB_REPO_URL: string = (
  (import.meta.env?.VITE_GITHUB_REPO_URL as string | undefined) ?? ''
)
  .trim()
  .replace(/\/+$/, '');

export function githubIssuesUrl(repoUrl = QUIRE_GITHUB_REPO_URL): string | null {
  if (!repoUrl) return null;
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
