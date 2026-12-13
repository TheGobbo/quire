import { readWorkspaceMeta } from '../scripts/workspace-meta.mjs';
import { expect, type Locator, type Page, test } from './test';
import { openOptionsSection } from './helpers';

const { calVer: currentVersion } = readWorkspaceMeta();
const futureVersion = '2099.01.01';

/** Asserts the unboxed Quire glyph renders and its mull reads darker than the leaf ink. */
async function expectBrandGlyph(scope: Locator) {
  const mark = scope.getByTestId('topbar-brand-mark');
  await expect(mark).toBeVisible();
  await expect(mark).toHaveAttribute('data-brand-variant', 'glyph');
  await expect(mark.locator('path')).toHaveCount(3);
  const tones = await mark.evaluate((svg) => {
    // The mull token resolves currentColor where it is used, so a probe in the glyph's colour
    // paints the same tone the mull path does.
    const probe = document.createElement('span');
    probe.style.color = getComputedStyle(svg).color;
    probe.style.backgroundColor = 'var(--mk-mull-glyph)';
    svg.parentElement!.appendChild(probe);
    const ink = getComputedStyle(probe).color;
    const mull = getComputedStyle(probe).backgroundColor;
    probe.remove();
    const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;
    const luminance = (css: string) => {
      ctx.clearRect(0, 0, 1, 1);
      ctx.fillStyle = css;
      ctx.fillRect(0, 0, 1, 1);
      const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data;
      const lin = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
      return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
    };
    return { ink: luminance(ink), mull: luminance(mull) };
  });
  expect(tones.mull).toBeLessThan(tones.ink);
}

/** Decodes the live favicon data URL into SVG markup. */
async function readFaviconSvg(page: Page) {
  const href = (await page.locator('link[rel="icon"]').getAttribute('href')) ?? '';
  expect(href.startsWith('data:image/svg+xml,')).toBe(true);
  return decodeURIComponent(href.slice('data:image/svg+xml,'.length));
}

test.describe('Studio Shell, Theme & Explicit Updates', () => {
  test('boots with zero background phone-home, toggles theme, checks CalVer updates, and renders /download', async ({
    page,
  }, testInfo) => {
    let releaseFetches = 0;
    let mockVersion = currentVersion;

    await page.route('**/release.json', async (route) => {
      releaseFetches++;
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({
          version: mockVersion,
          notes: 'Test release manifest',
          assets: {
            linux_x86_64: {
              filename: `quire-${mockVersion}-linux-x86_64.tar.gz`,
              url: 'https://example.invalid/linux.tar.gz',
              sha256: 'deadbeef',
            },
            macos_arm64: {
              filename: `Quire-${mockVersion}-macos-arm64.app.zip`,
              url: 'https://example.invalid/macos-arm64.zip',
              sha256: 'cafebabe',
            },
            macos_x86_64: {
              filename: `Quire-${mockVersion}-macos-x86_64.app.zip`,
              url: 'https://example.invalid/macos-x86_64.zip',
              sha256: 'feedface',
            },
            windows_x86_64: {
              filename: `quire-${mockVersion}-windows-x86_64.zip`,
              url: 'https://example.invalid/windows.zip',
              sha256: 'baadf00d',
            },
          },
        }),
      });
    });

    await page.goto('/studio');
    const studio = page.locator('[data-quire-studio]');
    const expectedMode = testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm';
    await expect(studio).toHaveAttribute('data-quire-runtime', expectedMode);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // Never phones home on startup.
    expect(releaseFetches).toBe(0);

    // Light / Dark toggle updates root data-theme.
    const initialTheme = await page.evaluate(() => document.documentElement.dataset.theme);
    await page.getByTestId('btn-theme-toggle').click();
    const toggledTheme = await page.evaluate(() => document.documentElement.dataset.theme);
    expect(toggledTheme).not.toBe(initialTheme);

    // Settings dialog: Local MCP snippet (Native) + CalVer up-to-date & update-available checks.
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    if (expectedMode === 'local_native') {
      await openOptionsSection(page, 'advanced', 'settings-dialog');
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText(
        `${new URL(page.url()).origin}/mcp`,
      );
    }

    await openOptionsSection(page, 'help', 'settings-dialog');
    await page.getByTestId('settings-check-updates').click();
    await expect(page.getByTestId('settings-update-result')).toContainText(/up to date/i);
    expect(releaseFetches).toBe(1);

    mockVersion = futureVersion;
    await page.getByTestId('settings-check-updates').click();
    await expect(page.getByTestId('settings-update-result')).toContainText(futureVersion);
    expect(releaseFetches).toBe(2);

    // Navigate to /download, verify all 4 platform cards, and return cleanly to Studio.
    await page.getByTestId('settings-dialog').getByRole('button', { name: 'Download' }).click();
    await expect(page.getByTestId('download-view')).toBeVisible();
    for (const key of ['linux_x86_64', 'macos_arm64', 'macos_x86_64', 'windows_x86_64']) {
      await expect(page.getByTestId(`download-card-${key}`)).toBeVisible();
    }
    // The view reuses the manifest the update check fetched, and labels the return button Back to Studio.
    await expect(page.getByTestId('download-version-badge')).toContainText(futureVersion);
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    await expectBrandGlyph(page.getByTestId('bare-brand-home'));
    expect(releaseFetches).toBe(2);
    await page.getByTestId('download-back-studio').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  });

  test('Download page shows Back to Studio and the version pill before any update check', async ({
    page,
  }, testInfo) => {
    let releaseFetches = 0;
    await page.route('**/release.json', async (route) => {
      releaseFetches++;
      await route.fulfill({
        status: 200,
        contentType: 'application/json',
        body: JSON.stringify({ version: currentVersion, assets: {} }),
      });
    });

    if (testInfo.project.name === 'local-native') {
      await page.goto('/download');
    } else {
      await page.goto('/studio');
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await page.getByTestId('btn-settings').click();
      await expect(page.getByTestId('settings-dialog')).toBeVisible();
      await openOptionsSection(page, 'help', 'settings-dialog');
      await page
        .getByTestId('settings-dialog')
        .getByRole('button', { name: 'Native App' })
        .click();
    }

    await expect(page.getByTestId('download-view')).toBeVisible();
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    await expectBrandGlyph(page.getByTestId('bare-brand-home'));
    await page.emulateMedia({ colorScheme: 'dark' });
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    await expectBrandGlyph(page.getByTestId('bare-brand-home'));
    const badge = page.getByTestId('download-version-badge');
    await expect(badge).toBeVisible();
    await expect(badge).toContainText(currentVersion);
    if (testInfo.project.name === 'local-native') {
      await expect(badge).toContainText('Installed');
      expect(releaseFetches).toBe(0);
    }

    await page.getByTestId('download-back-studio').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  });

  test('switches bookcloth accent presets and custom color, derives tokens in Light and Dark, and persists across reload', async ({
    page,
  }) => {
    const readAccentColors = () =>
      page.evaluate(() => {
        const probe = document.createElement('div');
        probe.style.color = 'var(--q-accent)';
        probe.style.backgroundColor = 'var(--q-accent-subtle)';
        probe.style.borderColor = 'var(--q-accent-fill)';
        document.body.appendChild(probe);
        const cs = getComputedStyle(probe);
        const out = {
          theme: document.documentElement.dataset.theme ?? null,
          accentAttr: document.documentElement.dataset.accent ?? null,
          customVar: document.documentElement.style.getPropertyValue('--q-accent-custom').trim(),
          stored: window.localStorage.getItem('quire.accent'),
          accent: cs.color,
          subtle: cs.backgroundColor,
          fill: cs.borderColor,
        };
        probe.remove();
        return out;
      });

    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // Start in explicit Light mode with default Garnet accent.
    await page.getByTestId('btn-settings').click();
    const settingsDialog = page.getByTestId('settings-dialog');
    await expect(settingsDialog).toBeVisible();
    await page.getByTestId('settings-theme-control').getByRole('radio', { name: 'Light' }).click();

    const garnetLight = await readAccentColors();
    expect(garnetLight.accentAttr).toBeNull();
    // The favicon is the Nip A tile in the live accent fill.
    await expect.poll(() => readFaviconSvg(page)).toContain('fill="#cc4343"');

    // Switch to Forest preset and verify computed --q-accent and --q-accent-subtle update.
    await page.getByTestId('settings-accent-forest').click();
    const forestLight = await readAccentColors();
    expect(forestLight.accentAttr).toBe('forest');
    expect(forestLight.stored).toBe('forest');
    expect(forestLight.accent).not.toBe(garnetLight.accent);
    expect(forestLight.subtle).not.toBe(garnetLight.subtle);
    await expect.poll(() => readFaviconSvg(page)).toContain('fill="#368362"');

    // Switch to Dark mode and confirm Forest adapts both ink and fill tokens while staying AA-clean.
    await page.getByTestId('settings-theme-control').getByRole('radio', { name: 'Dark' }).click();
    const forestDark = await readAccentColors();
    expect(forestDark.theme).toBe('dark');
    expect(forestDark.accent).not.toBe(forestLight.accent);
    expect(forestDark.fill).not.toBe(forestDark.accent);
    await expect.poll(() => readFaviconSvg(page)).toContain('fill="#26664b"');
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.auditLayout().contrastIssues))
      .toEqual([]);

    // Pick an extreme neon cyan custom accent: OKLCH clamping must keep AA contrast in Dark and Light.
    const customInput = page.getByTestId('settings-accent-custom');
    await customInput.fill('#00ffff');
    const customDark = await readAccentColors();
    expect(customDark.accentAttr).toBe('custom');
    expect(customDark.customVar).toBe('#00ffff');
    expect(customDark.stored).toBe('custom:#00ffff');
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.auditLayout().contrastIssues))
      .toEqual([]);

    await page.getByTestId('settings-theme-control').getByRole('radio', { name: 'Light' }).click();
    const customLight = await readAccentColors();
    expect(customLight.theme).toBe('light');
    expect(customLight.accent).not.toBe(customDark.accent);
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.auditLayout().contrastIssues))
      .toEqual([]);

    // Persists across full reload via theme-init.js + ThemeProvider.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const afterReload = await readAccentColors();
    expect(afterReload.accentAttr).toBe('custom');
    expect(afterReload.customVar).toBe('#00ffff');
    expect(afterReload.stored).toBe('custom:#00ffff');

    // Resetting back to Garnet clears data-accent and --q-accent-custom.
    await page.getByTestId('btn-settings').click();
    await expect(settingsDialog).toBeVisible();
    await page.getByTestId('settings-accent-garnet').click();
    const restored = await readAccentColors();
    expect(restored.accentAttr).toBeNull();
    expect(restored.customVar).toBe('');
    expect(restored.accent).toBe(garnetLight.accent);
    await settingsDialog.getByRole('button', { name: 'Close' }).click();

    // Legacy persisted 'oxblood' accent migrates silently to default Garnet on reload.
    await page.evaluate(() => localStorage.setItem('quire.accent', 'oxblood'));
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const migrated = await readAccentColors();
    expect(migrated.accentAttr).toBeNull();
    expect(migrated.accent).toBe(garnetLight.accent);
  });

  test('promotes Browser PWA install above Local Native cards on /download with device steps, prompt flow, standalone detection, and clean mobile/dark layout', async ({
    page,
    browser,
  }, testInfo) => {
    const isNative = testInfo.project.name === 'local-native';

    await page.goto('/download');
    await expect(page.getByTestId('download-view')).toBeVisible();
    await expect(page.getByTestId('download-native-section')).toBeVisible();
    await expect(page.getByTestId('download-first-run')).toBeVisible();

    if (isNative) {
      await expect(page.getByTestId('download-pwa-section')).toHaveCount(0);
      // Even with a slow `/api/info` probe on reload, Local Native never flashes the Browser PWA card.
      await page.route('**/api/info', async (route) => {
        await new Promise((r) => setTimeout(r, 150));
        await route.continue();
      });
      await page.addInitScript(() => {
        const obs = new MutationObserver(() => {
          if (document.querySelector('[data-testid="download-pwa-section"]')) {
            (window as unknown as { __sawPwaFlash?: boolean }).__sawPwaFlash = true;
          }
        });
        obs.observe(document, { childList: true, subtree: true });
      });
      await page.reload();
      await expect(page.getByTestId('download-native-section')).toBeVisible();
      const sawPwaDuringReload = await page.evaluate(
        () => Boolean((window as unknown as { __sawPwaFlash?: boolean }).__sawPwaFlash),
      );
      expect(sawPwaDuringReload).toBe(false);
      await expect(page.getByTestId('download-pwa-section')).toHaveCount(0);
      return;
    }

    // Browser Mode promotes Option 1 (PWA) above Option 2 (Local Native).
    const pwaSection = page.getByTestId('download-pwa-section');
    const nativeSection = page.getByTestId('download-native-section');
    await expect(pwaSection).toBeVisible();
    await expect(page.getByTestId('download-native-perks')).toBeVisible();

    const pwaBox = await pwaSection.boundingBox();
    const nativeBox = await nativeSection.boundingBox();
    expect(pwaBox).not.toBeNull();
    expect(nativeBox).not.toBeNull();
    expect(pwaBox!.y).toBeLessThan(nativeBox!.y);

    // Device selector defaults to desktop on Desktop Chrome and switches cleanly between guides.
    await expect(page.getByTestId('download-pwa-steps-desktop')).toBeVisible();
    await page.getByTestId('download-pwa-device-ios').click();
    await expect(page.getByTestId('download-pwa-steps-ios')).toBeVisible();
    await expect(page.getByTestId('download-pwa-steps-ios')).toContainText('Open as Web App');
    await page.getByTestId('download-pwa-device-android').click();
    await expect(page.getByTestId('download-pwa-steps-android')).toBeVisible();
    await expect(page.getByTestId('download-pwa-steps-android')).toContainText('Install app');
    await page.getByTestId('download-pwa-device-desktop').click();
    await expect(page.getByTestId('download-pwa-steps-desktop')).toBeVisible();

    // Synthetic beforeinstallprompt reveals the one-click Install now button and handles acceptance.
    await page.evaluate(() => {
      const ev = new Event('beforeinstallprompt', { cancelable: true }) as Event & {
        prompt: () => Promise<void>;
        userChoice: Promise<{ outcome: 'accepted' | 'dismissed'; platform: string }>;
      };
      (window as unknown as { __pwaPromptCalls?: number }).__pwaPromptCalls = 0;
      ev.prompt = async () => {
        (window as unknown as { __pwaPromptCalls: number }).__pwaPromptCalls += 1;
      };
      ev.userChoice = Promise.resolve({ outcome: 'accepted', platform: 'web' });
      window.dispatchEvent(ev);
    });
    const installBtn = page.getByTestId('download-pwa-install');
    await expect(installBtn).toBeVisible();
    await installBtn.click();
    const installedNotice = page.getByTestId('download-pwa-installed');
    await expect(installedNotice).toBeVisible();
    await expect(installedNotice).toHaveAttribute('role', 'status');
    await expect(installedNotice).toHaveAttribute('aria-live', 'polite');
    expect(
      await page.evaluate(() => (window as unknown as { __pwaPromptCalls?: number }).__pwaPromptCalls),
    ).toBe(1);

    // On narrow phone widths (360px), the check icon inside the install status box must not shrink.
    await page.setViewportSize({ width: 360, height: 740 });
    const iconBox = await installedNotice.locator('svg').boundingBox();
    expect(iconBox).not.toBeNull();
    expect(iconBox!.width).toBeGreaterThanOrEqual(14);

    // Layout and contrast audit on Light and Dark at desktop and phone viewports.
    for (const vp of [
      { width: 1280, height: 900 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      for (const theme of ['light', 'dark'] as const) {
        const current = await page.evaluate(() => document.documentElement.dataset.theme);
        if (current !== theme) {
          await page.getByTestId('btn-theme-toggle').click();
          await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        }
        await expect
          .poll(() =>
            page.evaluate(() => {
              const a = window.__quireAgent.auditLayout();
              return {
                clipped: a.clippedControls,
                overflow: a.horizontalOverflows,
                contrast: a.contrastIssues,
                occluded: a.occludedControls,
                errors: a.runtimeErrors,
              };
            }),
          )
          .toEqual({
            clipped: [],
            overflow: [],
            contrast: [],
            occluded: [],
            errors: [],
          });
      }
    }

    // Standalone PWA context + iPhone UA: detects standalone mode and auto-selects iPhone & iPad guide.
    const baseURL = testInfo.project.use.baseURL;
    const iosStandaloneCtx = await browser.newContext({
      baseURL,
      viewport: { width: 390, height: 844 },
      userAgent:
        'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1',
    });
    try {
      const iosPage = await iosStandaloneCtx.newPage();
      await iosPage.addInitScript(() => {
        Object.defineProperty(navigator, 'standalone', { value: true, configurable: true });
      });
      await iosPage.goto('/download');
      await expect(iosPage.getByTestId('download-pwa-standalone')).toBeVisible();
      await expect(iosPage.getByTestId('download-pwa-install')).toHaveCount(0);
      await expect(iosPage.getByTestId('download-pwa-steps-ios')).toBeVisible();
      // Mobile visitors should not get a "For your OS" badge on desktop binary cards.
      await expect(iosPage.getByTestId('download-native-section')).not.toContainText('For your OS');
    } finally {
      await iosStandaloneCtx.close();
    }
  });
});
