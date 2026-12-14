import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { detectVisitorPlatform } from './DownloadView';

const PANELS_DIR = path.dirname(fileURLToPath(import.meta.url));

describe('detectVisitorPlatform', () => {
  it('returns null on mobile, tablet, and unsupported Linux ARM browsers', () => {
    expect(
      detectVisitorPlatform({
        userAgent:
          'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36',
        platform: 'Linux armv8l',
        maxTouchPoints: 5,
      }),
    ).toBeNull();

    expect(
      detectVisitorPlatform({
        userAgent:
          'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1',
        platform: 'iPhone',
        maxTouchPoints: 5,
      }),
    ).toBeNull();

    expect(
      detectVisitorPlatform({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15',
        platform: 'MacIntel',
        maxTouchPoints: 5,
      }),
    ).toBeNull();

    expect(
      detectVisitorPlatform({
        userAgent: 'Mozilla/5.0 (X11; Linux aarch64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
        platform: 'Linux aarch64',
        maxTouchPoints: 0,
      }),
    ).toBeNull();
  });

  it('detects desktop platforms accurately, including Apple Silicon Macs with frozen Intel UAs', () => {
    expect(
      detectVisitorPlatform({
        userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
        platform: 'Linux x86_64',
        maxTouchPoints: 0,
      }),
    ).toBe('linux_x86_64');

    expect(
      detectVisitorPlatform({
        userAgent:
          'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36',
        platform: 'Win32',
        maxTouchPoints: 0,
      }),
    ).toBe('windows_x86_64');

    expect(
      detectVisitorPlatform({
        userAgent:
          'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15',
        platform: 'MacIntel',
        maxTouchPoints: 0,
      }),
    ).toBe('macos_arm64');

    expect(
      detectVisitorPlatform({
        userAgent: 'Darwin/24.0.0',
        platform: 'Darwin',
        maxTouchPoints: 0,
      }),
    ).toBe('macos_arm64');
  });
});

describe('DownloadView surface and test-id invariants', () => {
  const css = readFileSync(path.join(PANELS_DIR, 'DownloadView.module.css'), 'utf8');
  const tsx = readFileSync(path.join(PANELS_DIR, 'DownloadView.tsx'), 'utf8');

  it('uses a flat workbench ground with card tokens, kit focus tokens, and zero raw colors', () => {
    expect(css).toContain('--q-bg-workbench');
    expect(css).not.toContain('--q-grad-bench');
    expect(tsx).not.toContain('q-ground-endpaper');
    expect(css).toContain('--q-bg-card');
    expect(css).toContain('--q-focus-ring');
    // Download links inherit the kit's primary and secondary focus rings.
    expect(tsx).not.toMatch(/<a\s/);
    expect(css).not.toMatch(/border-top:\s*3px/);
    expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|lab|lch)\(/);
  });

  it('preserves every stable download view test id', () => {
    for (const id of [
      'download-view',
      'download-back-studio',
      'download-home-link',
      'download-version-badge',
      'download-check-updates',
      'download-pwa-section',
      'download-pwa-standalone',
      'download-pwa-installed',
      'download-pwa-install',
      'download-pwa-device',
      'download-pwa-device-desktop',
      'download-pwa-device-ios',
      'download-pwa-device-android',
      'download-native-section',
      'download-native-perks',
      'download-manifest-fallback',
      'download-releases-fallback-link',
      'download-update-status',
      'download-first-run',
    ]) {
      expect(tsx, `missing test id ${id}`).toContain(id);
    }
  });
});
