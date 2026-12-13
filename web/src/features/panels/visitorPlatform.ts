export type PlatformKey = 'linux_x86_64' | 'macos_arm64' | 'macos_x86_64' | 'windows_x86_64';

export function detectVisitorPlatform(
  nav: Pick<Navigator, 'userAgent' | 'platform' | 'maxTouchPoints'> | undefined =
    typeof navigator === 'undefined' ? undefined : navigator,
): PlatformKey | null {
  if (!nav) return null;
  const ua = `${nav.userAgent ?? ''} ${nav.platform ?? ''}`.toLowerCase();
  if (/android|iphone|ipad|ipod|mobile|crios|fxios/.test(ua)) return null;
  if ((nav.maxTouchPoints ?? 0) > 1 && ua.includes('macintosh')) return null;
  // Check macOS before Windows because `darwin` contains `win`. Modern Mac browsers freeze the UA
  // to `Intel Mac OS X` even on Apple Silicon, so default desktop Macs to the Apple Silicon build.
  if (/macintosh|mac os x|macintel|darwin/.test(ua)) return 'macos_arm64';
  if (/windows|win32|win64|wow64/.test(ua)) return 'windows_x86_64';
  if (ua.includes('linux') && !/aarch64|arm64|armv\d|riscv/.test(ua)) return 'linux_x86_64';
  return null;
}
