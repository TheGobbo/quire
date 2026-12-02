import { describe, expect, it } from 'vitest';
import { detectVisitorPlatform } from './DownloadView';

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
