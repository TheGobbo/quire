import { readWorkspaceMeta } from '../scripts/workspace-meta.mjs';
import { expect, test } from './test';

const { calVer: currentVersion } = readWorkspaceMeta();
const futureVersion = '2099.01.01';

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
      await expect(page.getByTestId('settings-mcp-url-block')).toContainText(
        'http://127.0.0.1:7429/mcp',
      );
    }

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
    const logo = page.getByTestId('bare-brand-home').locator('img[src="/favicon.svg"]');
    await expect(logo).toBeVisible();
    await expect
      .poll(async () => logo.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(0);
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
      await page
        .getByTestId('settings-dialog')
        .getByRole('button', { name: 'Native App' })
        .click();
    }

    await expect(page.getByTestId('download-view')).toBeVisible();
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    const logo = page.getByTestId('bare-brand-home').locator('img[src="/favicon.svg"]');
    await expect(logo).toBeVisible();
    await expect
      .poll(async () => logo.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(0);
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
});
