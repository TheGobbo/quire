import { afterEach, describe, expect, it, vi } from 'vitest';
import { calVerToSemVer, semVerToCalVer } from '../../scripts/workspace-meta.mjs';
import {
  APP_VERSION,
  compareCalVer,
  fetchReleaseManifest,
  githubIssuesUrl,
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

describe('githubIssuesUrl', () => {
  it('links the repository issue chooser', () => {
    expect(githubIssuesUrl('https://github.com/o/r')).toBe('https://github.com/o/r/issues/new/choose');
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

  it('rejects an HTTP error and an invalid version', async () => {
    respond(404, {});
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('HTTP 404');
    respond(200, { version: 'nightly' });
    await expect(fetchReleaseManifest('/release.json')).rejects.toThrow('Invalid release.json');
  });
});
