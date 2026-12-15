import { rm } from 'node:fs/promises';
import type { ViteDevServer } from 'vite';
import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import type { LayoutAudit } from '../src/ui/agent';
import { expect, test, type Locator, type Page } from './test';

// The Kitchen Sink lives only on the dev server. Share one isolated instance across input modes.
test.describe.configure({ mode: 'default' });
let server: ViteDevServer;
let cacheDir: string;
test.beforeAll(async () => {
  const { createServer } = await import('vite');
  cacheDir = test.info().outputPath('vite');
  server = await createServer({
    cacheDir,
    configLoader: 'runner',
    server: { host: '127.0.0.1', hmr: false, watch: null },
  });
  await server.listen(0);
});
test.afterAll(async () => {
  await server?.close();
  if (cacheDir) await rm(cacheDir, { recursive: true, force: true });
});

async function checkControls(page: Page, message: string) {
  await expect.poll(() => page.evaluate(() => {
    const { clippedControls, horizontalOverflows, overlappingControls, offCentreControls, runtimeErrors } =
      (window as unknown as { __quireAgent: { auditLayout(): LayoutAudit } }).__quireAgent.auditLayout();
    const problems: unknown[] = [
      ...clippedControls, ...horizontalOverflows, ...overlappingControls, ...offCentreControls, ...runtimeErrors,
    ];
    // A switch can cover a group caption without overlapping another interactive control.
    for (const group of document.querySelectorAll('[data-q-slot="ribbon-group"]')) {
      const caption = group.querySelector('[data-q-slot="ribbon-group-label"]')!;
      const text = document.createRange();
      text.selectNodeContents(caption);
      const top = text.getBoundingClientRect().top;
      for (const control of group.querySelectorAll('button, [data-q-slot="switch"]')) {
        const gap = top - control.getBoundingClientRect().bottom;
        if (gap < 0) {
          const label = control.getAttribute('aria-label') || control.textContent;
          problems.push({ caption: caption.textContent, control: label, gap });
        }
      }
    }
    return problems;
  }), { message }).toEqual([]);
}

for (const hasTouch of [false, true]) {
  test.describe(hasTouch ? 'Touch' : 'Pointer', () => {
    test.use({ hasTouch, colorScheme: hasTouch ? 'dark' : 'light', reducedMotion: 'reduce' });

    test('Kitchen Sink actions stay readable and reachable as language and available space change', async ({ page }) => {
      await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
      const id = (name: string) => page.getByTestId(name);
      const activate = (button: Locator) => hasTouch ? button.tap() : button.click();
      const input = id('ks-command-label');
      const command = id('ks-signatures');
      const save = id('ks-save');
      const cancel = id('ks-cancel');
      await input.waitFor();
      const rootSize = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));

      for (const { code, label } of SUPPORTED_LOCALES) {
        await test.step(code, async () => {
          await activate(id('ks-locale-select'));
          await activate(page.getByRole('option', { name: label, exact: true }));
          await expect(page.locator('html')).toHaveAttribute('lang', code);
          await page.evaluate(async () => { await document.fonts.ready; });

          for (const width of hasTouch ? [390, 1024] : [1366, 1024]) {
            const height = width === 390 ? 844 : 768;
            const size = width === 1024 ? rootSize * 1.25 : rootSize;
            await page.setViewportSize({ width, height });
            await page.evaluate(px => { document.documentElement.style.fontSize = px + 'px'; }, size);
            await id('ks-commands').evaluate(el => el.scrollIntoView({ block: 'center' }));
            await checkControls(page, `${code} ${width}×${height} at ${size}px`);
          }

          const idle = await save.boundingBox();
          await activate(save);
          await expect(save).toHaveAttribute('aria-busy', 'true');
          expect(await save.boundingBox()).toEqual(idle);
          await save.press('Tab');
          await expect(cancel).toBeFocused();
          await page.keyboard.press('Enter');
          await expect(save).toBeEnabled();

          await activate(command);
          await expect(command).toHaveAttribute('aria-pressed', 'true');
          await checkControls(page, `${code} 1024×768 pressed`);
          await command.press('Space');
          await expect(command).toHaveAttribute('aria-pressed', 'false');
        });
      }

      // Cross the actual content width on both sides, including after a button shrinks again.
      const toolbar = id('ks-commands');
      const next = toolbar.locator('[data-q-slot="ribbon-scroll-next"]');
      const initial = await command.evaluate(el => el.clientWidth);
      for (const caption of ['Farbabstimmungsprofil', 'Page registration settings', 'P', '']) {
        await test.step(caption || 'Restore catalog label', async () => {
          await input.fill(caption);
          await expect(command.locator('[data-q-slot="ribbon-label"]')).toHaveText(
            caption || (await input.getAttribute('placeholder'))!,
          );
          await activate(command);
          await expect(command).toHaveAttribute('aria-pressed', 'true');
          await checkControls(page, `Pressed: ${caption}`);
          const fit = await toolbar.evaluate(el => {
            const style = getComputedStyle(el);
            const padding = parseFloat(style.paddingInlineStart) + parseFloat(style.paddingInlineEnd);
            const group = el.querySelector('[data-q-slot="ribbon-group"]')!;
            return Math.round(group.getBoundingClientRect().width + padding);
          });
          for (const delta of [-2, 2]) {
            await toolbar.evaluate((el, width) => { el.style.width = width + 'px'; }, fit + delta);
            await expect(next).toHaveCount(delta < 0 ? 1 : 0);
            await checkControls(page, `${caption} in ${fit + delta}px`);
            if (delta < 0) {
              await activate(next);
              await expect(next).toHaveCount(0);
              await expect(id('ks-warnings').locator('[data-q-slot="ribbon-label"]')).toBeInViewport({ ratio: 1 });
            }
          }
          await expect(toolbar.locator('[data-q-slot="ribbon-scroll-prev"]')).toHaveCount(0);
          await toolbar.evaluate(el => { el.style.width = ''; });
          await command.press('Space');
          await expect(command).toHaveAttribute('aria-pressed', 'false');
        });
      }
      await expect.poll(() => command.evaluate(el => el.clientWidth)).toBe(initial);
    });
  });
}
