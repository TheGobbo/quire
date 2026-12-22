import { buildSamplePng } from './fixtures';
import {
  cleanupUploadedOrnaments, dismissVisibleNotices, openStudio, openTab, settleAnimations,
} from './helpers';
import { expect, type Page, test } from './test';

const DESKTOP = { width: 1366, height: 860 };
const PHONE = { width: 390, height: 844 };
const PARTS = ['The Long Field', 'The Short Winter'] as const;
const MANUSCRIPT = `# ${PARTS[0]}

## Sowing

Seed went down in the last week of March, while the ground was still cold.

## Harvest

By August the carts were full, and nobody spoke of the frost.

# ${PARTS[1]}

## Frost

It came in one night and stayed until the thaw.
`;

/** Red, and three times as wide as tall, so its pixels tell it from the black title and rule. */
const LOZENGE = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 40"><path d="M0 20 60 0l60 20-60 20z" fill="#f00"/></svg>',
);
const FULL_PAGE = Buffer.from(
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 148 210"><path d="M0 0h148v210H0z" fill="#264"/></svg>',
);

/** Imports a book in two parts and opens Book Pages at the first divider's Ornament section. */
async function openOrnament(page: Page, viewport = DESKTOP) {
  await openStudio(page, viewport);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'fields.md', mimeType: 'text/markdown', buffer: Buffer.from(MANUSCRIPT),
  });
  await openTab(page, 'design');
  await page.getByTestId('ribbon-book-pages').click();
  await choosePage(page, PARTS[0]);
  await page.getByTestId('book-pages-tab-ornament').click();
}

/** Picks a page in the rail, or in the sheet that replaces it on a phone. */
async function choosePage(page: Page, title: string) {
  const picker = page.getByTestId('book-pages-phone-picker-trigger');
  await expect(page.getByTestId('page-design-dialog')).toBeVisible();
  if (await picker.isVisible()) await picker.click();
  await page.locator('[data-testid^="book-pages-card-div:"]').filter({ hasText: title }).click();
  await expect(page.getByTestId('book-pages-active-title')).toHaveText(title);
}

/** Adds an image to the ornament library through Manage ornaments and returns to Book Pages. */
async function addOrnament(page: Page, name: string, buffer: Buffer = LOZENGE) {
  const [id, type] = name.split('.');
  await page.getByTestId('book-pages-manage-ornaments').click();
  await expect(page.getByTestId('page-design-dialog')).toBeHidden();
  await page.getByTestId('assets-ornament-file').setInputFiles({
    name, mimeType: type === 'svg' ? 'image/svg+xml' : 'image/png', buffer,
  });
  await expect(page.getByTestId(`asset-thumb-ornaments-${id}`)).toBeVisible();
  await page.keyboard.press('Escape');
  await expectBackOnOrnament(page);
}

/** Assets has closed and Book Pages is back on the Ornament section. */
async function expectBackOnOrnament(page: Page) {
  await expect(page.getByTestId('assets-dialog')).toBeHidden();
  await expect(page.getByTestId('page-design-dialog')).toBeVisible();
  await expect(page.getByTestId('book-pages-tab-ornament')).toHaveAttribute('aria-selected', 'true');
}

async function pickOrnament(page: Page, name: string, target = 'divider') {
  await page.getByTestId(`select-${target}-ornament`).click();
  await page.getByRole('option', { name, exact: true }).click();
}

async function setNumber(page: Page, testId: string, value: string) {
  const input = page.getByTestId(testId);
  await input.fill(value);
  await input.press('Enter');
}

/**
 * What the page preview shows, read from its pixels: the parts from top to bottom, and where
 * each prints in millimetres from the top of the page. `null` while the page has no image.
 */
function readPreview(page: Page) {
  return page.getByTestId('book-pages-stage-paper').evaluate(async (paper) => {
    const img = paper.querySelector('img');
    if (!img || !(await img.decode().then(() => true, () => false))) return null;
    const PER_MM = 8;
    const canvas = document.createElement('canvas');
    // The page image is sized in points; the browser reports that in CSS pixels, 96 to the inch.
    canvas.width = Math.round(((img.naturalWidth * 25.4) / 96) * PER_MM);
    canvas.height = Math.round(((img.naturalHeight * 25.4) / 96) * PER_MM);
    const { width, height } = canvas;
    const ctx = canvas.getContext('2d')!;
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, 0, width, height);
    ctx.drawImage(img, 0, 0, width, height);
    const { data } = ctx.getImageData(0, 0, width, height);
    const rows: Record<'art' | 'title' | 'rule', number[]> = { art: [], title: [], rule: [] };
    let strength = 0;
    for (let y = 0; y < height; y += 1) {
      let art = false;
      let ink = 0;
      let run = 0;
      for (let x = 0; x < width; x += 1) {
        const at = (y * width + x) * 4;
        const [r, g] = [data[at], data[at + 1]];
        // Red on white keeps its full red channel at any opacity; ink over it does not.
        if (r > 250 && g < 230) {
          art = true;
          strength = Math.max(strength, 255 - g);
        }
        // The rule is the only unbroken line of ink on the page.
        ink = r < 200 ? ink + 1 : 0;
        run = Math.max(run, ink);
      }
      if (art) rows.art.push(y);
      if (run > 24 * PER_MM) rows.rule.push(y);
      else if (run > 0) rows.title.push(y);
    }
    const span = (ys: number[]) =>
      ys.length ? { top: ys[0] / PER_MM, bottom: (ys.at(-1)! + 1) / PER_MM } : null;
    const parts = { art: span(rows.art), title: span(rows.title), rule: span(rows.rule) };
    const order = Object.entries(parts)
      .flatMap(([name, at]) => (at ? [{ name, middle: at.top + at.bottom }] : []))
      .sort((a, b) => a.middle - b.middle)
      .map(({ name }) => name);
    return { ...parts, order, opacity: Math.round((strength / 255) * 100) };
  });
}

type Preview = NonNullable<Awaited<ReturnType<typeof readPreview>>>;

/** Waits until the preview shows `parts` from top to bottom and returns what it reads there. */
async function expectParts(page: Page, parts: string[], also: (preview: Preview) => boolean = () => true) {
  let shown: Preview | null = null;
  await expect.poll(async () => {
    shown = await readPreview(page);
    return shown && also(shown) ? shown.order : shown;
  }).toEqual(parts);
  return shown!;
}

const near = (got: number, mm: number) => Math.abs(got - mm) < 0.4;
const faded = ({ opacity }: Preview, percent: number) => Math.abs(opacity - percent) <= 1;

async function expectAuditClean(page: Page, where: string) {
  await dismissVisibleNotices(page);
  await settleAnimations(page);
  const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
  expect(audit, where).toMatchObject({
    clippedControls: [], horizontalOverflows: [], overlappingControls: [], overlayOverlaps: [],
    occludedControls: [], offCentreControls: [], contrastIssues: [], disabledParityIssues: [],
    runtimeErrors: [],
  });
  expect(audit.belowFoldControls.filter((c) => !c.containerScrollable), where).toEqual([]);
}

test.describe('ornaments in a book without Parts', () => {
  for (const [target, title, warning] of [
    ['title', 'Title Page', 'Title page ornament'],
    ['end', 'End-of-Book Page', 'End page ornament'],
  ] as const) {
    test(`${title} previews and resets its own ornament and opens it from the Inspector`, async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      await openStudio(page, DESKTOP);
      await id('input-import-file').setInputFiles({
        name: 'Fields.md', mimeType: 'text/markdown',
        buffer: Buffer.from('# Sowing\n\nSeed went down in March.\n\n# Harvest\n\nThe carts were full.'),
      });
      await openTab(page, 'design');
      await id('ribbon-book-pages').click();
      await id(`book-pages-card-${target}`).click();
      await expect(page.locator('[data-testid^="book-pages-card-div:"]')).toHaveCount(0);
      if (target === 'end') await id('page-design-include-switch').click();
      await id('book-pages-tab-ornament').click();
      try {
        const initial = target === 'title' ? ['title'] : ['title', 'rule'];
        await expectParts(page, initial);
        await expect(id('page-design-ornament-scope')).toContainText('only to this page');
        await addOrnament(page, 'lozenge.svg');
        await pickOrnament(page, 'lozenge', target);
        await id(`${target}-ornament-position-above`).click();
        await expectParts(page, ['art', ...initial]);
        await id(`switch-${target}-rule`).click();
        await expectParts(page, target === 'title' ? ['art', 'title', 'rule'] : ['art', 'title']);
        await id('book-pages-reset').click();
        await expectParts(page, initial);
        await expect(id('book-pages-reset')).toBeDisabled();

        await addOrnament(page, 'coarse.png', buildSamplePng(40, 12));
        await pickOrnament(page, 'coarse', target);
        await expect(id(`book-pages-${target}-ornament-dpi`)).toContainText('DPI');
        await id('book-pages-close').click();
        await id('status-inspector-toggle').click();
        const tab = id('inspector-tab-images');
        if ((await tab.getAttribute('aria-expanded')) !== 'true') await tab.click();
        const images = id('inspector-section-images');
        await expect(images).toContainText(warning);
        await images.getByRole('button', { name: /Book Pages · Ornament/ }).click();
        await expect(id('book-pages-active-title')).toHaveText(title);
        await expectBackOnOrnament(page);
        await id('book-pages-manage-ornaments').click();
        await expect(id(`assets-ornament-${target}-page-badge-coarse`)).toBeVisible();
        await id('remove-ornament-coarse').click();
        await id('confirm-remove-inuse-asset').click();
        await expect(id('assets-remove-inuse-confirm')).toBeHidden();
        await page.keyboard.press('Escape');
        await expectBackOnOrnament(page);
        await expect(id(`select-${target}-ornament`)).toContainText('None');
        await expectParts(page, initial);
      } finally {
        await cleanupUploadedOrnaments(page, ['lozenge', 'coarse'], DESKTOP.width);
      }
    });
  }
});

test.describe('divider page ornaments', () => {
  test('the preview prints the ornament and the rule where each setting puts them', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openOrnament(page);
    try {
      await expectParts(page, ['title', 'rule']);
      await expect(id('divider-ornament-position-above')).toBeDisabled();
      await expect(id('input-divider-ornament-gap')).toBeEnabled();
      await addOrnament(page, 'lozenge.svg');

      await pickOrnament(page, 'lozenge');
      const below = await expectParts(page, ['title', 'art', 'rule']);
      expect(below.art!.bottom - below.art!.top).toBeCloseTo(14, 0);
      expect(below.rule!.top - below.art!.bottom).toBeCloseTo(4, 0);
      await expect(id('input-divider-ornament-opacity')).toBeDisabled();
      await expect(id('book-pages-reason-ornament-opacity')).toBeVisible();

      await id('divider-ornament-position-above').click();
      await expectParts(page, ['art', 'title', 'rule']);
      await setNumber(page, 'input-divider-ornament-height', '22');
      await expectParts(page, ['art', 'title', 'rule'], ({ art }) => near(art!.bottom - art!.top, 22));
      const { title, rule } = await expectParts(page, ['art', 'title', 'rule']);
      const space = rule!.top - title!.bottom;
      await setNumber(page, 'input-divider-ornament-gap', '9');
      await expectParts(page, ['art', 'title', 'rule'], (now) =>
        near(now.rule!.top - now.title!.bottom, space + 5));

      // Behind the title the art starts faded, and the whole stack prints over it.
      await id('divider-ornament-position-behind').click();
      await expect(id('input-divider-ornament-opacity')).toHaveValue('30');
      const covers = ({ art, title, rule }: Preview) =>
        art!.top < title!.top && art!.bottom > (rule ?? title)!.bottom;
      await expectParts(page, ['title', 'art', 'rule'], (now) => covers(now) && faded(now, 30));
      await setNumber(page, 'input-divider-ornament-opacity', '70');
      await expectParts(page, ['title', 'art', 'rule'], (now) => covers(now) && faded(now, 70));

      // Without the rule nothing stacks with the title, so the gap has nothing to space.
      await id('switch-divider-rule').click();
      await expect(id('input-divider-ornament-gap')).toBeDisabled();
      await expect(id('page-design-gap-reason')).toBeVisible();
      await expect.poll(async () => (await readPreview(page))?.rule ?? 'none').toBe('none');

      // The other divider prints the same ornament: the settings are the book's.
      await choosePage(page, PARTS[1]);
      await expect(id('book-pages-tab-ornament')).toHaveAttribute('aria-selected', 'true');
      await expect(id('select-divider-ornament')).toContainText('lozenge');
      await expect.poll(async () => {
        const other = await readPreview(page);
        return other && [other.rule, faded(other, 70), covers(other)];
      }).toEqual([null, true, true]);

      await id('book-pages-reset').click();
      await expectParts(page, ['title', 'rule']);
      await expect(id('select-divider-ornament')).toContainText('None');
      await expect(id('input-divider-ornament-gap')).toHaveValue('4');
      await expect(id('book-pages-reset')).toBeDisabled();
    } finally {
      await cleanupUploadedOrnaments(page, ['lozenge'], DESKTOP.width);
    }
  });

  test('full-page artwork replaces the ornament on its own divider and says so', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openOrnament(page);
    try {
      await addOrnament(page, 'lozenge.svg');
      await pickOrnament(page, 'lozenge');
      await expectParts(page, ['title', 'art', 'rule']);

      await id('page-design-file-input').setInputFiles({
        name: 'field-plate.svg', mimeType: 'image/svg+xml', buffer: FULL_PAGE,
      });
      await expect(id('book-pages-artwork-frame')).toBeVisible();
      await id('book-pages-tab-ornament').click();
      const controls = [
        'select-divider-ornament', 'book-pages-manage-ornaments', 'divider-ornament-position-above',
        'input-divider-ornament-height', 'input-divider-ornament-opacity', 'switch-divider-rule',
        'input-divider-ornament-gap',
      ];
      for (const control of controls) await expect(id(control)).toBeDisabled();
      await expect(id('page-design-ornament-reason')).toHaveText('Full-page artwork replaces the ornament and rule on this page');
      await expect(id('page-design-ornament-scope')).toBeVisible();
      await expect(id('book-pages-reset')).toHaveCount(0);
      await expectAuditClean(page, 'with artwork');

      await choosePage(page, PARTS[1]);
      await expect(id('select-divider-ornament')).toBeEnabled();
      await expect(id('page-design-ornament-reason')).toHaveCount(0);
      await expectParts(page, ['title', 'art', 'rule']);

      await choosePage(page, PARTS[0]);
      await id('book-pages-tab-artwork').click();
      await id('page-design-artwork-select').click();
      await page.getByRole('option', { name: 'None (built-in typography)' }).click();
      await id('book-pages-tab-ornament').click();
      await expect(id('select-divider-ornament')).toBeEnabled();
      await expectParts(page, ['title', 'art', 'rule']);
    } finally {
      await cleanupUploadedOrnaments(page, ['lozenge'], DESKTOP.width);
    }
  });

  test('a low-resolution ornament is reported and traced back to its section, and removing it clears it', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openOrnament(page);
    try {
      await addOrnament(page, 'coarse.png', buildSamplePng(40, 12));
      await pickOrnament(page, 'coarse');
      await expect(id('book-pages-divider-ornament-dpi')).toHaveText(/DPI/);
      await id('book-pages-close').click();
      await expect(id('page-design-dialog')).toBeHidden();

      await id('status-inspector-toggle').click();
      const tab = id('inspector-tab-images');
      if ((await tab.getAttribute('aria-expanded')) !== 'true') await tab.click();
      const images = id('inspector-section-images');
      await expect(images).toContainText('Divider ornament');
      await images.getByRole('button', { name: /Book Pages · Ornament/ }).click();
      await expect(id('book-pages-active-title')).toHaveText(PARTS[0]);
      await expect(id('book-pages-tab-ornament')).toHaveAttribute('aria-selected', 'true');

      await id('book-pages-manage-ornaments').click();
      await expect(id('assets-ornament-divider-badge-coarse')).toBeVisible();
      await id('remove-ornament-coarse').click();
      await id('confirm-remove-inuse-asset').click();
      // The row goes first. Until the confirmation closes too, it takes the Escape below.
      await expect(id('assets-remove-inuse-confirm')).toBeHidden();
      await expect(id('remove-ornament-coarse')).toBeHidden();
      await page.keyboard.press('Escape');
      await expectBackOnOrnament(page);
      await expect(id('select-divider-ornament')).toContainText('None');
      await expectParts(page, ['title', 'rule']);
    } finally {
      await cleanupUploadedOrnaments(page, ['coarse'], DESKTOP.width);
    }
  });

  for (const [device, viewport] of [['a desktop', DESKTOP], ['a phone', PHONE]] as const) {
    test(`closing Assets on ${device} returns to the divider it was opened from`, async ({ page }) => {
      await openOrnament(page, viewport);
      await choosePage(page, PARTS[1]);
      const manage = page.getByTestId('book-pages-manage-ornaments');
      await manage.click();
      await expect(page.getByTestId('assets-dialog')).toBeVisible();
      if (viewport === PHONE) await page.goBack();
      else await page.keyboard.press('Escape');
      await expectBackOnOrnament(page);
      await expect(page.getByTestId('book-pages-active-title')).toHaveText(PARTS[1]);
      await expect(manage).toBeFocused();
    });
  }

  for (const locale of ['en', 'de', 'fr'] as const) {
    test(`the Ornament section fits every window in both themes (${locale})`, async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      await page.addInitScript((tag) => window.localStorage.setItem('quire.locale', tag), locale);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await openOrnament(page);
      try {
        await addOrnament(page, 'lozenge.svg');
        await pickOrnament(page, 'lozenge');
        await expectParts(page, ['title', 'art', 'rule']);
        for (const [width, height] of [[1366, 768], [1024, 768], [760, 700], [390, 844], [320, 568]]) {
          await page.setViewportSize({ width, height });
          await expect(id('book-pages-tab-ornament')).toHaveAttribute('aria-selected', 'true');
          for (const position of ['below', 'behind']) {
            await id(`divider-ornament-position-${position}`).click();
            for (const colorScheme of ['light', 'dark'] as const) {
              await page.emulateMedia({ colorScheme });
              await expect(page.locator('html')).toHaveAttribute('data-theme', colorScheme);
              await expectAuditClean(page, `${width}x${height} ${colorScheme} ${position}`);
            }
          }
          await expect(id('book-pages-reset')).toBeInViewport({ ratio: 1 });
          await expect(id('book-pages-close')).toBeInViewport({ ratio: 1 });
        }
      } finally {
        await page.setViewportSize(DESKTOP);
        await cleanupUploadedOrnaments(page, ['lozenge'], DESKTOP.width);
      }
    });
  }
});
