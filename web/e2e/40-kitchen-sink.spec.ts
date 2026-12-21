import { readFileSync } from 'node:fs';
import { rm } from 'node:fs/promises';
import type { ViteDevServer } from 'vite';
import { kitchenPath, sampleText, type KitchenCase } from '../src/dev/kitchenCase';
import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import type { LayoutAudit } from '../src/ui/agent';
import { segmentedChoiceFaults } from './helpers';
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

// The link replays the initial specimen. Input, browser, theme and viewport belong to Playwright.
async function exercise(
  page: Page,
  sample: Pick<KitchenCase, 'sample' | 'text' | 'count' | 'dir'>,
  run: (check: () => Promise<void>) => Promise<void> = check => check(),
) {
  const { locale, size, host, ribbonWidth, environment } = await page.evaluate(id => {
    const root = document.documentElement;
    const target = document.getElementById(id)!;
    const host = (target.querySelector('[role="toolbar"]') ?? target).clientWidth;
    const ribbonWidth = document.querySelector('[data-testid="ks-ribbon-toolbar"]')!.clientWidth;
    return {
      locale: root.lang, size: parseFloat(getComputedStyle(root).fontSize), host, ribbonWidth,
      environment: `${innerWidth}×${innerHeight} ${root.dataset.theme} ${navigator.language} touch=${navigator.maxTouchPoints}`,
    };
  }, sample.sample);
  const path = kitchenPath({ ...sample, locale, size, width: sample.sample === 'commands' ? host : undefined });
  const engine = page.context().browser()?.browserType().name();
  const message = `${path} · host ${host}px · ${engine} ${environment}`;
  const ribbon = kitchenPath({ sample: 'ribbon', locale, size, width: ribbonWidth });
  await test.step(message, () => run(() => checkControls(page, message, ribbon)));
}

async function checkControls(page: Page, message: string, ribbon: string) {
  await expect.poll(() => page.evaluate(link => {
    const { clippedControls, horizontalOverflows, overlappingControls, offCentreControls, runtimeErrors } =
      (window as unknown as { __quireAgent: { auditLayout(): LayoutAudit } }).__quireAgent.auditLayout();
    const problems: unknown[] = [
      ...clippedControls, ...horizontalOverflows, ...overlappingControls, ...offCentreControls, ...runtimeErrors,
    ];
    // A switch can cover a group caption without overlapping another interactive control. A
    // launcher belongs to the caption row, so only the body's controls are checked.
    for (const group of document.querySelectorAll('[data-q-slot="ribbon-group"]')) {
      const caption = group.querySelector('[data-q-slot="ribbon-group-label"]')!;
      const text = document.createRange();
      text.selectNodeContents(caption.firstChild!);
      const top = text.getBoundingClientRect().top;
      const body = '[data-q-slot="ribbon-group-body"]';
      for (const control of group.querySelectorAll(`${body} button, ${body} [data-q-slot="switch"]`)) {
        const gap = top - control.getBoundingClientRect().bottom;
        if (gap < 0) {
          const label = control.getAttribute('aria-label') || control.textContent;
          problems.push({
            caption: caption.textContent, control: label, gap,
            replay: group.closest('[data-testid="ks-ribbon-toolbar"]') ? link : undefined,
          });
        }
      }
    }
    return problems;
  }, ribbon), { message }).toEqual([]);
}

function contentWidth(toolbar: Locator) {
  return toolbar.evaluate(el => {
    const style = getComputedStyle(el);
    const padding = parseFloat(style.paddingInlineStart) + parseFloat(style.paddingInlineEnd);
    const group = el.querySelector('[data-q-slot="ribbon-group"]')!;
    return Math.round(group.getBoundingClientRect().width + padding);
  });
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
            await exercise(page, { sample: 'commands' });
          }

          await exercise(page, { sample: 'commands' }, async check => {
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
            await check();
            await command.press('Space');
            await expect(command).toHaveAttribute('aria-pressed', 'false');
          });

          await activate(id('ks-popover'));
          await activate(id('ks-match-case'));
          await expect(id('ks-match-case')).toBeVisible();
          await checkControls(page, code, 'popover');
          await page.keyboard.press('Escape');
          await expect(id('ks-popover')).toBeFocused();
        });
      }

      // Cross the actual content width on both sides, including after a button shrinks again.
      const toolbar = id('ks-commands');
      const next = toolbar.locator('[data-q-slot="ribbon-scroll-next"]');
      const initial = await command.evaluate(el => el.clientWidth);
      for (const text of ['compound', 'phrase', 'short', undefined] as const) {
        const caption = text ? sampleText[text] : '';
        const sample = { sample: 'commands', text } as const;
        await input.fill(caption);
        await exercise(page, sample, async check => {
          await expect(command.locator('[data-q-slot="ribbon-label"]')).toHaveText(
            caption || (await input.getAttribute('placeholder'))!,
          );
          await activate(command);
          await expect(command).toHaveAttribute('aria-pressed', 'true');
          await check();
        });
        const fit = await contentWidth(toolbar);
        for (const delta of [-2, 2]) {
          await toolbar.evaluate((el, width) => { el.style.width = width + 'px'; }, fit + delta);
          await exercise(page, sample, async check => {
            await expect(next).toHaveCount(delta < 0 ? 1 : 0);
            await check();
            if (delta < 0) {
              await activate(next);
              await expect(next).toHaveCount(0);
              await expect(id('ks-warnings').locator('[data-q-slot="ribbon-label"]')).toBeInViewport({ ratio: 1 });
            }
          });
        }
        await expect(toolbar.locator('[data-q-slot="ribbon-scroll-prev"]')).toHaveCount(0);
        await toolbar.evaluate(el => { el.style.width = ''; });
        await command.press('Space');
        await expect(command).toHaveAttribute('aria-pressed', 'false');
      }
      await expect.poll(() => command.evaluate(el => el.clientWidth)).toBe(initial);
    });
  });
}

test('Property-sheet choices stay whole and reachable as language, width and text size change', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
  const choices = page.getByTestId('ks-opt-client').getByRole('radio');
  await expect(choices).toHaveCount(4);
  const rootSize = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));
  for (const { code, label } of SUPPORTED_LOCALES) {
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.evaluate(() => { document.documentElement.style.fontSize = ''; });
    await page.getByTestId('ks-locale-select').click();
    await page.getByRole('option', { name: label, exact: true }).click();
    await expect(page.locator('html')).toHaveAttribute('lang', code);
    for (const width of [320, 360, 390, 401]) {
      for (const scale of [1, 1.25, 1.5]) {
        await page.setViewportSize({ width, height: 844 });
        await page.evaluate(async (px) => {
          document.documentElement.style.fontSize = `${px}px`;
          await document.fonts.ready;
        }, rootSize * scale);
        const where = `${code} at ${width}px, ${scale * 100}% text`;
        expect(await segmentedChoiceFaults(choices), where).toEqual([]);
        // Arrowing to the last choice shows its focus ring.
        await choices.first().click();
        for (let step = 1; step < 4; step++) await page.keyboard.press('ArrowRight');
        await expect(choices.last()).toBeFocused();
        expect(await choices.last().evaluate((el) => getComputedStyle(el).outlineStyle), where).not.toBe('none');
      }
    }
  }
});

function catalog(locale: string): Record<string, string> {
  return JSON.parse(readFileSync(new URL(`../src/i18n/locales/${locale}.json`, import.meta.url), 'utf8'));
}

test('Replaying an editable caption and a mirrored toolbar leaves preferences intact', async ({ page }) => {
  const base = server.resolvedUrls!.local[0];
  const sample = { sample: 'commands', locale: 'fr', text: 'expanded', size: 17.5 } as const;
  const input = page.getByTestId('ks-command-label');
  const toolbar = page.getByTestId('ks-commands');
  const command = page.getByTestId('ks-signatures');
  await page.goto(new URL('/kitchen-sink?locale=bad&size=Infinity&text=private#commands', base).href);
  await expect(input).toHaveValue('');
  await page.evaluate(() => localStorage.setItem('quire.locale', 'es'));
  await page.goto(new URL(kitchenPath(sample), base).href);
  await expect(input).toHaveAttribute('placeholder', catalog(sample.locale)['impose.signaturesMap']);
  await expect(input).toHaveValue(/^⟦.*\u0301.*⟧$/);
  await expect(toolbar).toBeInViewport({ ratio: 1 });
  await page.evaluate(async () => { await document.fonts.ready; });
  await expect(command.locator('[data-q-slot="ribbon-label"]')).toHaveText(await input.inputValue());
  const narrow = { ...sample, width: await contentWidth(toolbar) - 2, dir: 'rtl' } as const;
  await page.goto(new URL(kitchenPath(narrow), base).href);
  await expect(input).toHaveAttribute('placeholder', catalog(sample.locale)['impose.signaturesMap']);
  await expect(input).toHaveValue(/^⟦.*\u0301.*⟧$/);
  await exercise(page, narrow, async check => {
    await expect(toolbar).toHaveCSS('direction', 'rtl');
    expect(await toolbar.evaluate(el => el.clientWidth)).toBe(narrow.width);
    const next = toolbar.locator('[data-q-slot="ribbon-scroll-next"]');
    await next.click();
    await expect(next).toHaveCount(0);
    const warnings = page.getByTestId('ks-warnings');
    await expect(warnings.locator('[data-q-slot="ribbon-label"]')).toBeInViewport({ ratio: 1 });
    await warnings.click();
    await expect(warnings).toHaveAttribute('aria-pressed', 'true');
    await check();
  });
  const scrollTop = () => page.getByTestId('kitchen-sink-page').evaluate(el => el.scrollTop);
  const before = await scrollTop();
  await input.fill(sampleText.token);
  await exercise(page, { ...narrow, text: 'token' }, async check => {
    await expect(command.locator('[data-q-slot="ribbon-label"]')).toHaveText(sampleText.token);
    await input.press('Tab');
    await expect(command).toBeFocused();
    await expect(command.locator('[data-q-slot="ribbon-label"]')).toBeInViewport({ ratio: 1 });
    await command.press('Space');
    await expect(command).toHaveAttribute('aria-pressed', 'true');
    expect(await scrollTop()).toBe(before);
    await check();
  });
  await page.getByTestId('ks-locale-select').click();
  await page.getByRole('option', { name: 'Deutsch' }).click();
  await expect(page.locator('html')).toHaveAttribute('lang', 'de');
  expect(await page.evaluate(() => localStorage.getItem('quire.locale'))).toBe('es');
});

test('Imported page notices keep the title and plural readable and the action reachable', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  for (const [locale, count, form] of [['pt-BR', 0, 'other'], ['fr', 1, 'one'], ['de', 123456, 'other']] as const) {
    const sample = { sample: 'notices', locale, count, text: 'token' } as const;
    const messages = catalog(locale);
    const pages = new Intl.NumberFormat(locale).format(count);
    const trigger = page.getByTestId('ks-raise-toast-btn');
    await page.goto(new URL(kitchenPath(sample), server.resolvedUrls!.local[0]).href);
    await trigger.waitFor();
    await exercise(page, sample, async check => {
      await expect(trigger).toContainText(messages['bookshelf.pdfPages'].replace('{pages}', pages));
      await expect(trigger).toBeInViewport({ ratio: 1 });
      await trigger.click();
      const toast = page.getByTestId('toast-ok');
      await expect(toast).toContainText(messages[`toast.importedPages.${form}`]
        .replace('{title}', sampleText.token).replace('{count}', pages));
      await expect(toast).toBeInViewport({ ratio: 1 });
      expect(await toast.evaluate(el => el.scrollWidth - el.clientWidth)).toBe(0);
      const action = page.getByTestId('toast-action-ok');
      await action.click();
      await expect(toast).toHaveCount(0);
      await expect(trigger).toBeFocused();
      await check();
    });
  }
});

test('the options dialog footer resets only the active section', async ({ page }) => {
  await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
  await page.getByTestId('ks-open-options-dialog').click();
  const dialog = page.getByTestId('ks-options-dialog');
  const reset = dialog.getByTestId('ks-opt-dialog-reset');
  const style = dialog.getByTestId('ks-opt-style');
  const heads = dialog.getByTestId('ks-opt-running-heads');
  await expect(reset).toHaveText('Reset Chapter Opener');
  await expect(reset).toBeDisabled();
  await style.click();
  await page.getByRole('option', { name: 'Modern Flush-Left' }).click();
  await expect(reset).toBeEnabled();

  // Running Heads is still at its defaults, so its reset waits until one of its settings changes.
  await dialog.getByTestId('options-section-heads').click();
  await expect(reset).toHaveText('Reset Running Heads');
  await expect(reset).toBeDisabled();
  await heads.click();
  await expect(heads).toHaveAttribute('aria-checked', 'false');
  await reset.click();
  await expect(heads).toHaveAttribute('aria-checked', 'true');
  await expect(reset).toBeDisabled();
  await expect(dialog.getByTestId('ks-opt-dialog-close')).toBeFocused();

  // The opener kept its style until its own reset.
  await dialog.getByTestId('options-section-opener').click();
  await expect(style).toContainText('Modern Flush-Left');
  await reset.click();
  await expect(style).toContainText('Classic Editorial Centered Ornament');
  await expect(reset).toBeDisabled();
});

test('a refused ornament glyph holds the list rows behind the dialog guard until it is kept or discarded', async ({
  page,
}) => {
  await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
  await page.getByTestId('ks-open-options-list').click();
  const dialog = page.getByTestId('ks-options-dialog');
  const glyph = dialog.getByTestId('ks-opt-ornament-glyph');
  const error = dialog.getByTestId('ks-opt-ornament-glyph-error');
  const guard = dialog.getByTestId('dialog-dirty-guard');
  const row = dialog.getByTestId('ks-opt-list-row-3');
  await expect(dialog).toContainText('Pressed: none');

  // QBlurCommitInput: a blank glyph is refused on Enter, and the draft stays for the reader to fix.
  await glyph.fill('   ');
  await glyph.press('Enter');
  await expect(error).toBeVisible();
  await expect(glyph).toHaveValue('   ');

  // The field showed its own drawing; back on the list, a row's action leaves through
  // requestGuard, so the refused draft asks first.
  await dialog.getByTestId('ks-opt-view-list').click();
  await row.click();
  await expect(guard).toBeVisible();
  await dialog.getByTestId('dialog-dirty-keep').click();
  await expect(guard).toBeHidden();
  await expect(dialog).toContainText('Pressed: none');
  await expect(error).toBeVisible();

  await row.click();
  await expect(guard).toBeVisible();
  await dialog.getByTestId('dialog-dirty-discard').click();
  await expect(guard).toBeHidden();
  await expect(dialog).toContainText('Pressed: 3');
  await expect(glyph).toHaveValue('* * *');
  await expect(error).toHaveCount(0);
});

test('an options dialog list stage scrolls its rows under a cue and keeps each one reachable', async ({ page }) => {
  for (const [width, height] of [[1366, 768], [390, 844]] as const) {
    await page.setViewportSize({ width, height });
    await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
    await page.getByTestId('ks-open-options-list').click();
    const dialog = page.getByTestId('ks-options-dialog');
    // The opening shows the view it asked for, not its section's own.
    await expect(dialog.getByTestId('ks-opt-view-list')).toHaveAttribute('aria-checked', 'true');
    const scroller = dialog.locator('[data-q-slot="options-figure-scroll"]');
    const cue = dialog.locator('[data-q-slot="options-stage"]').getByTestId('dialog-scroll-cue');
    await expect(cue).toBeVisible();
    // A portrait phone gives the list several rows, not the figure height of a drawing.
    const rows = await scroller.evaluate((el) => el.clientHeight);
    expect(rows, `${width}x${height}`).toBeGreaterThan(width < 640 ? 240 : 300);

    // Keyboard focus walks the rows and the stage scrolls each one into view above the cue.
    const last = dialog.getByTestId('ks-opt-list-row-40');
    await expect(last).not.toBeInViewport();
    await dialog.getByTestId('ks-opt-list-row-1').focus();
    for (let i = 1; i < 40; i += 1) await page.keyboard.press('Tab');
    await expect(last).toBeFocused();
    await expect(last).toBeInViewport({ ratio: 1 });
    await expect(cue).toHaveCount(0);
    // The head stays above the rows, whatever row is in view.
    await expect(dialog.getByTestId('ks-opt-list-head')).toBeInViewport({ ratio: 1 });
    await page.keyboard.press('Enter');
    await expect(dialog).toContainText('Pressed: 40');

    const audit = await page.evaluate(() =>
      (window as unknown as { __quireAgent: { auditLayout(): LayoutAudit } }).__quireAgent.auditLayout());
    expect([
      ...audit.clippedControls, ...audit.overlappingControls, ...audit.horizontalOverflows, ...audit.runtimeErrors,
    ], `${width}x${height}`).toEqual([]);
  }
});

test('An options info row spans the sheet on the card surface with readable ink in Light and Dark', async ({ page }) => {
  await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
  const note = page.getByTestId('ks-opt-info');
  await expect(note).toBeVisible();
  for (const theme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: theme });
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    // The note paints with the neutral tokens, never a status hue, and fills its row.
    const paint = await note.evaluate((el) => {
      const probe = document.createElement('p');
      probe.style.cssText =
        'background-color: var(--q-bg-card); border: var(--q-border-w) solid var(--q-border-subtle); color: var(--q-ink-secondary)';
      el.parentElement!.append(probe);
      const [mine, want] = [getComputedStyle(el), getComputedStyle(probe)];
      const rowEl = el.closest('[data-field]')!;
      const row = rowEl.getBoundingClientRect();
      const pad = getComputedStyle(rowEl);
      const content = row.width - parseFloat(pad.paddingLeft) - parseFloat(pad.paddingRight);
      const box = el.getBoundingClientRect();
      const result = {
        background: mine.backgroundColor === want.backgroundColor,
        border: mine.borderTopColor === want.borderTopColor,
        ink: mine.color === want.color,
        fills: Math.abs(box.width - content) < 2,
      };
      probe.remove();
      return result;
    });
    expect(paint, theme).toEqual({ background: true, border: true, ink: true, fills: true });
    const audit = await page.evaluate(() =>
      (window as unknown as { __quireAgent: { auditLayout(): LayoutAudit } }).__quireAgent.auditLayout());
    expect(
      audit.contrastIssues.filter((issue) => issue.testId === 'ks-opt-info'),
      theme,
    ).toEqual([]);
  }
});

test('Shift extends the last checkbox gesture by pointer or Space without selecting text', async ({ page }) => {
  await page.goto(new URL('kitchen-sink', server.resolvedUrls!.local[0]).href);
  const item = (n: number) => page.getByTestId('ks-range-' + n);
  const all = page.getByTestId('ks-checkbox-indeterminate');
  await expect(all).toHaveAttribute('aria-checked', 'mixed');
  await item(2).click();
  await item(4).click({ modifiers: ['Shift'] });
  await expect(item(4)).toBeFocused();
  await expect(all).toBeChecked();
  expect(await page.evaluate(() => window.getSelection()?.toString())).toBe('');
  await item(1).press('Shift+Space');
  await expect(all).toHaveAttribute('aria-checked', 'false');
  await item(4).click();
  await expect(item(3)).not.toBeChecked();
  await item(1).click({ modifiers: ['Shift'] });
  await expect(all).toBeChecked();
  const result = await page.evaluate(() => window.__quireAgent.act({
    steps: [{ ref: 'Ch. 4', action: 'setChecked', args: [false] }],
  }));
  expect(result.ok).toBe(true);
  await expect(item(4)).not.toBeChecked();
  await expect(item(3)).toBeChecked();
  await page.getByText('Ch. 1', { exact: true }).click({ modifiers: ['Shift'] });
  await expect(item(1)).toBeFocused();
  await expect(all).toHaveAttribute('aria-checked', 'false');
  await page.keyboard.press('Space');
  await expect(item(1)).toBeChecked();
  await expect(item(2)).not.toBeChecked();
});
