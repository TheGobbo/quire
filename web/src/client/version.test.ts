import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { calVerToSemVer, semVerToCalVer } from '../../scripts/workspace-meta.mjs';
import {
  APP_VERSION,
  buildGithubIssueUrl,
  compareCalVer,
  fetchReleaseManifest,
  GITHUB_DIAGNOSTICS_TRUNCATED_NOTE,
  isAllowedReleaseUrl,
  parseReleaseManifest,
  QUIRE_GITHUB_REPO_URL,
  QUIRE_SITE_URL,
  RELEASE_MANIFEST_TIMEOUT_MS,
  type GithubIssueRuntime,
  MAX_GITHUB_ISSUE_URL_LEN,
  parseCalVer,
} from './version';

describe('APP_VERSION', () => {
  it('is valid ISO CalVer', () => {
    expect(parseCalVer(APP_VERSION)).not.toBeNull();
  });
});

describe('calVerToSemVer / semVerToCalVer', () => {
  const pairs = [
    ['2026.11.25', '2026.11.25'],
    ['2026.12.01', '2026.12.1'],
    ['2027.01.05', '2027.1.5'],
    ['2026.12.01.2', '2026.12.1+2'],
    ['2026.11.29.10', '2026.11.29+10'],
  ];

  it('map each version to the other form and back', () => {
    for (const [calVer, semVer] of pairs) {
      expect(calVerToSemVer(calVer)).toBe(semVer);
      expect(semVerToCalVer(semVer)).toBe(calVer);
    }
  });

  it('reject the other form and out-of-range input', () => {
    for (const bad of ['2026.12.1', '2026.12.01.1', '2026.13.01', '2026.12.1+2', '26.12.01', '0999.01.01']) {
      expect(() => calVerToSemVer(bad), bad).toThrow();
    }
    for (const bad of ['2026.12.01', '2026.12.1.2', '2026.12.1+1', '2026.12.1+02', '2026.0.1']) {
      expect(() => semVerToCalVer(bad), bad).toThrow();
    }
  });
});

describe('parseCalVer', () => {
  it('parses ISO CalVer with and without a hotfix', () => {
    expect(parseCalVer('2026.11.25')).toEqual([2026, 11, 25, 0]);
    expect(parseCalVer('2026.12.01')).toEqual([2026, 12, 1, 0]);
    expect(parseCalVer('2026.12.01.2')).toEqual([2026, 12, 1, 2]);
    expect(parseCalVer(' 2026.11.25 ')).toEqual([2026, 11, 25, 0]);
  });

  it('rejects non-ISO and malformed versions', () => {
    for (const bad of [
      '',
      '2026.11',
      '2026.12.1',
      '2026.12.1+2',
      '2026.12.01.1',
      '2026.11.25.2.1',
      '2026.13.01',
      '2026.00.10',
      '2026.01.32',
      '2023.01.01',
      '2026.1.1+',
      '2026.1.1-rc.1',
      'v2026.11.25',
      'latest',
    ]) {
      expect(parseCalVer(bad), bad).toBeNull();
    }
  });
});

describe('compareCalVer', () => {
  it('orders by date, then hotfix', () => {
    expect(compareCalVer('2026.11.25', '2026.12.01')).toBe(-1);
    expect(compareCalVer('2026.12.01', '2026.12.01.2')).toBe(-1);
    expect(compareCalVer('2026.12.01.10', '2026.12.01.2')).toBe(1);
    expect(compareCalVer('2027.01.01', '2026.12.31.9')).toBe(1);
    expect(compareCalVer('2026.12.01', '2026.12.01')).toBe(0);
  });
});

describe('buildGithubIssueUrl', () => {
  it('links the repository issue chooser when called without prefill', () => {
    expect(buildGithubIssueUrl('https://github.com/o/r')).toEqual({
      url: 'https://github.com/o/r/issues/new/choose',
      truncated: false,
    });
    expect(buildGithubIssueUrl('https://github.com/o/r/')).toEqual({
      url: 'https://github.com/o/r/issues/new/choose',
      truncated: false,
    });
  });

  it('prefills the bug report form with field IDs and runtime options matching bug_report.yml', () => {
    const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
    const bugTemplate = fs.readFileSync(
      path.join(repoRoot, '.github/ISSUE_TEMPLATE/bug_report.yml'),
      'utf8',
    );
    for (const id of ['version', 'runtime', 'environment', 'diagnostics']) {
      expect(bugTemplate).toMatch(new RegExp(`^\\s*id:\\s*${id}\\s*$`, 'm'));
    }
    const runtimes: GithubIssueRuntime[] = ['Browser (WASM)', 'Local Native', 'CLI / MCP'];
    for (const option of runtimes) {
      expect(bugTemplate).toContain(`- ${option}`);
    }

    const built = buildGithubIssueUrl('https://github.com/o/r', {
      version: '2026.12.01',
      runtime: 'Browser (WASM)',
      environment: 'Mozilla/5.0 Test',
      diagnostics: 'Quire: 2026.12.01 · Browser (WASM)\nProblems this session: 0',
    });
    expect(built.truncated).toBe(false);
    const parsed = new URL(built.url);
    expect(parsed.origin + parsed.pathname).toBe('https://github.com/o/r/issues/new');
    expect(parsed.searchParams.get('template')).toBe('bug_report.yml');
    expect(parsed.searchParams.get('version')).toBe('2026.12.01');
    expect(parsed.searchParams.get('runtime')).toBe('Browser (WASM)');
    expect(parsed.searchParams.get('environment')).toBe('Mozilla/5.0 Test');
    expect(parsed.searchParams.get('diagnostics')).toContain('Problems this session: 0');
  });

  it('caps oversized diagnostics safely within the URL limit without splitting surrogate pairs', () => {
    const hugeLines = Array.from({ length: 400 }, (_, i) => `line ${i}: éàü 📖 trace event`).join(
      '\n',
    );
    const built = buildGithubIssueUrl('https://github.com/o/r', {
      version: '2026.12.01',
      runtime: 'Local Native',
      environment: 'Linux',
      diagnostics: hugeLines,
    });
    expect(built.truncated).toBe(true);
    expect(built.url.length).toBeLessThanOrEqual(MAX_GITHUB_ISSUE_URL_LEN);

    const diag = new URL(built.url).searchParams.get('diagnostics') ?? '';
    expect(diag).toContain(GITHUB_DIAGNOSTICS_TRUNCATED_NOTE.trim());
    // Ensure no unpaired UTF-16 surrogates remain after truncation (`encodeURIComponent` throws on lone surrogates).
    expect(() => encodeURIComponent(diag)).not.toThrow();
  });
});

describe('fetchReleaseManifest', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const respond = (status: number, body: unknown) =>
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(JSON.stringify(body), { status })),
    );

  it('returns a manifest with a valid version', async () => {
    respond(200, { version: '2026.12.01', assets: {} });
    await expect(fetchReleaseManifest('/release.json')).resolves.toEqual({
      version: '2026.12.01',
      assets: {},
    });
  });

  it('rejects an HTTP error, an invalid version, and a body that is not JSON', async () => {
    respond(404, {});
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('HTTP 404');
    respond(500, {});
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('HTTP 500');
    respond(200, { version: 'nightly' });
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('Invalid release.json');
    respond(200, null);
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('Invalid release.json');
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('<!doctype html>', { status: 200 })),
    );
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow(SyntaxError);
  });

  it('gives up on a stalled server after the timeout and clears its timer when done', async () => {
    vi.useFakeTimers();
    try {
      vi.stubGlobal(
        'fetch',
        vi.fn(
          (_url: string, init?: RequestInit) =>
            new Promise<Response>((_resolve, reject) => {
              init?.signal?.addEventListener('abort', () =>
                reject(new DOMException('The operation was aborted.', 'AbortError')),
              );
            }),
        ),
      );
      const pending = fetchReleaseManifest('/release.json');
      const settled = expect(pending).rejects.toThrow(/abort/i);
      await vi.advanceTimersByTimeAsync(RELEASE_MANIFEST_TIMEOUT_MS - 1);
      expect(vi.getTimerCount()).toBe(1);
      await vi.advanceTimersByTimeAsync(1);
      await settled;
      expect(vi.getTimerCount()).toBe(0);

      respond(200, { version: '2026.12.01' });
      await fetchReleaseManifest('/release.json');
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('validates optional manifest fields, enforces official HTTPS release URLs, and discards malformed asset entries', () => {
    const validSha = 'a'.repeat(64);
    const repoRelease = `${QUIRE_GITHUB_REPO_URL}/releases/tag/v2026.12.01`;
    const repoDownload = `${QUIRE_GITHUB_REPO_URL}/releases/download/v2026.12.01/quire-linux.tar.gz`;
    const siteDownload = `${QUIRE_SITE_URL}/downloads/Quire-macos-arm64.app.zip`;

    expect(isAllowedReleaseUrl(repoRelease)).toBe(true);
    expect(isAllowedReleaseUrl(repoDownload)).toBe(true);
    expect(isAllowedReleaseUrl(siteDownload)).toBe(true);

    // Reject non-HTTPS, credentials, unexpected hosts, other GitHub repos, and traversal.
    for (const bad of [
      'http://bookbinder.party/release.json',
      'javascript:alert(1)',
      'https://evil.example/quire.zip',
      `https://user:pass@bookbinder.party/quire.zip`,
      'https://github.com/other-org/other-repo/releases/tag/v1',
      `${QUIRE_GITHUB_REPO_URL}/releases/../../other-org/other-repo/releases/tag/v1`,
      `${QUIRE_GITHUB_REPO_URL}/issues/1`,
    ]) {
      expect(isAllowedReleaseUrl(bad), bad).toBe(false);
    }

    const parsed = parseReleaseManifest({
      version: ' 2026.12.01 ',
      published_at: 12345, // malformed -> dropped
      notes: { text: 'not a string' }, // malformed -> dropped
      release_url: 'https://evil.example/releases', // untrusted -> dropped
      assets: {
        linux_x86_64: { filename: 'quire-linux.tar.gz', url: repoDownload, sha256: validSha.toUpperCase() },
        macos_arm64: { filename: 'Quire-macos-arm64.app.zip', url: siteDownload, sha256: '' },
        macos_x86_64: { filename: '../escape.zip', url: repoDownload, sha256: validSha }, // traversal -> dropped
        windows_x86_64: { filename: 'quire-win.zip', url: 'https://evil.example/win.zip', sha256: validSha }, // untrusted -> dropped
      },
    });

    expect(parsed).toEqual({
      version: '2026.12.01',
      assets: {
        linux_x86_64: { filename: 'quire-linux.tar.gz', url: repoDownload, sha256: validSha },
        macos_arm64: { filename: 'Quire-macos-arm64.app.zip', url: siteDownload, sha256: '' },
      },
    });

    // Rejects assets with malformed non-empty sha256 hashes while preserving valid release_url & notes.
    const withBadHash = parseReleaseManifest({
      version: '2026.12.01',
      notes: 'Clean release notes',
      release_url: repoRelease,
      assets: {
        linux_x86_64: { filename: 'quire-linux.tar.gz', url: repoDownload, sha256: 'deadbeef' },
      },
    });
    expect(withBadHash).toEqual({
      version: '2026.12.01',
      notes: 'Clean release notes',
      release_url: repoRelease,
      assets: {},
    });
  });

  it('is served cross-origin and uncached, so the native Studio always reads the current release', () => {
    const headers = fs.readFileSync(new URL('../../public/_headers', import.meta.url), 'utf8');
    const block = headers.split(/\n(?=\S)/).find((b) => b.split('\n')[0].trim() === '/release.json');
    expect(block).toBeDefined();
    const rules = block!.split('\n').slice(1).map((line) => line.trim());
    expect(rules).toContain('Access-Control-Allow-Origin: *');
    expect(rules).toContain('Cache-Control: no-cache');
  });
});
