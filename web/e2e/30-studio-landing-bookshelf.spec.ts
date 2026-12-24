import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { expect, nativeLibraryEntries, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import {
  beginFirstLesson,
  chooseExport,
  expectBackLayerReleased,
  openOptionsSection,
  closeTutorialGuide,
  openStudio,
  openTab,
  readDownloadBuffer,
  readDraftMetas,
  seedBrowserShelfEntries,
  settleAnimations,
  settleRibbon,
  TUTORIAL_STEP_COUNT,
  waitForDraftSaved,
} from './helpers';

/**
 * The empty shell is one bookshelf. These specs pin what must hold in every state: a drop is
 * imported once, only the Import card shows the drop look, the grid keeps one geometry, a book
 * never shows twice, retired copy stays gone, and the tutorial controls name what they do.
 */

const TUTORIAL_KEY = 'quire.tutorial';
const TUTORIAL_STEPS = TUTORIAL_STEP_COUNT;
const TUTORIAL_TITLE = 'The Canterville Ghost';
const SAMPLE_TITLE = 'Landing Shelf Sample';
const SAMPLE_EPUB = buildSampleEpub({ title: SAMPLE_TITLE, chapters: 2, paragraphsPerChapter: 4 });

const DESKTOP = { width: 1366, height: 768 };
const COMPACT = { width: 1024, height: 768 };
const PHONE = { width: 390, height: 844 };
const SMALL_PHONE = { width: 320, height: 568 };
const NARROW_TABLET = { width: 561, height: 760 };
const TABLET = { width: 760, height: 768 };

interface AuditReport {
  clippedControls: unknown[];
  horizontalOverflows: unknown[];
  overlappingControls: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  offCentreControls: unknown[];
}

const auditLayout = (page: Page): Promise<AuditReport> =>
  page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );

const isNative = (projectName: string) => projectName === 'local-native';

interface DropFile {
  name: string;
  mimeType: string;
  bytes: number[];
}

/** Dispatches the events a real OS drop sends; they bubble from the card to the window listeners. */
async function dispatchFileDrag(
  page: Page,
  targetTestId: string,
  type: 'dragenter' | 'dragover' | 'drop' | 'dragleave',
  files: readonly DropFile[],
) {
  await page.evaluate(
    ({ targetTestId, type, files }) => {
      const target = document.querySelector(`[data-testid="${targetTestId}"]`);
      if (!target) throw new Error(`missing drop target ${targetTestId}`);
      const transfer = new DataTransfer();
      for (const f of files) {
        transfer.items.add(new File([new Uint8Array(f.bytes)], f.name, { type: f.mimeType }));
      }
      target.dispatchEvent(
        new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: transfer, relatedTarget: null }),
      );
    },
    { targetTestId, type, files },
  );
}

const sampleDrop = (name = 'dropped.epub'): DropFile[] => [
  { name, mimeType: 'application/epub+zip', bytes: Array.from(SAMPLE_EPUB) },
];

/** Opens the sample, exports its `.quire` archive and closes the book again. */
async function exportSampleQuire(page: Page): Promise<Buffer> {
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'sample.epub',
    mimeType: 'application/epub+zip',
    buffer: SAMPLE_EPUB,
  });
  await expect(page.getByTestId('project-title')).toHaveText(SAMPLE_TITLE, { timeout: 30_000 });
  const download = page.waitForEvent('download');
  await (await chooseExport(page, 'quire')).click();
  const archive = await readDownloadBuffer(await download);
  await page.getByTestId('ribbon-close-book').click();
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  return archive;
}

async function saveBook(page: Page, title: string, count: number, includeCover = false) {
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'ledger.epub',
    mimeType: 'application/epub+zip',
    buffer: buildSampleEpub({ title, includeCover, chapters: 2, paragraphsPerChapter: 3 }),
  });
  await expect(page.getByTestId('project-title')).toHaveText(title, { timeout: 30_000 });
  await openTab(page, 'file');
  await page.getByTestId('ribbon-open-bookshelf').click();
  await page.getByTestId('bookshelf-save-btn').click();
  await expect(page.locator('[data-testid^="bookshelf-entry-"]')).toHaveCount(count);
  await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
  await page.getByTestId('ribbon-close-book').click();
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

/**
 * Puts `count` books on the shelf and reloads the empty shell. The browser shelf is seeded in
 * IndexedDB; the native library is filled through the Bookshelf dialog, which the test fixture
 * empties again after the test.
 */
async function seedShelf(page: Page, projectName: string, count: number): Promise<string[]> {
  const archive = Array.from(await exportSampleQuire(page));
  if (isNative(projectName)) {
    for (let i = 1; i <= count; i += 1) {
      await saveBook(page, `Archived Ledger ${i}`, i);
    }
  } else {
    // Browser Storage already kept the exported sample when we closed it.
    if (count > 1) await seedBrowserShelfEntries(page, count - 1, archive);
  }
  await page.reload();
  await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
  return page.locator('[data-testid^="welcome-shelf-open-"]').evaluateAll((els) =>
    els.map((el) => el.getAttribute('data-testid')!.replace('welcome-shelf-open-', '')),
  );
}

async function writeTutorialRecord(
  page: Page,
  record: { bookId: string; step: number; status: 'active' | 'done' },
) {
  const bookKey = isNative(test.info().project.name)
    ? (await nativeLibraryEntries(page.request)).find((book) => book.project_id === record.bookId)?.book_key
    : undefined;
  await page.evaluate(
    ({ key, record, total }) =>
      window.localStorage.setItem(
        key,
        JSON.stringify({ v: 3, total, updatedAt: Date.now(), ...record }),
      ),
    { key: TUTORIAL_KEY, record: { ...record, bookKey }, total: TUTORIAL_STEPS },
  );
  await page.reload();
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
}

/** Ends the tutorial and returns to the shelf with the saved book. */
async function closeBookToShelf(page: Page) {
  await closeTutorialGuide(page);
  await openTab(page, 'file');
  await page.getByTestId('ribbon-close-book').click();
  await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
}

/**
 * Keeps the open tutorial book once it closes: the browser shelf autosaves it, and Local Native,
 * which deletes an unsaved draft on Close Book, needs it saved to the library.
 */
async function keepTutorialBook(page: Page, projectName: string, savedCopies = 1) {
  await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
  await beginFirstLesson(page);
  if (!isNative(projectName)) {
    await waitForDraftSaved(page, TUTORIAL_TITLE);
    return;
  }
  await openTab(page, 'file');
  await page.getByTestId('ribbon-open-bookshelf').click();
  await page.getByTestId('bookshelf-save-btn').click();
  await expect(page.locator('[data-testid^="bookshelf-entry-"]').filter({ hasText: TUTORIAL_TITLE })).toHaveCount(savedCopies);
  await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
}

/** The active tutorial appears once. A separately saved native checkpoint remains a library book. */
async function expectOneTutorialBook(page: Page, where: string, priorNativeId?: string) {
  await expect(page.getByTestId('welcome-tutorial-card'), where).toHaveCount(1);
  await expect(page.getByTestId('draft-recovery-banner'), where).toHaveCount(0);
  await expect(
    page.locator('[data-testid^="welcome-shelf-open-"]').filter({ hasText: TUTORIAL_TITLE }),
    where,
  ).toHaveCount(priorNativeId ? 1 : 0);
  if (priorNativeId) {
    await expect(page.getByTestId(`welcome-shelf-open-${priorNativeId}`)).toHaveText(TUTORIAL_TITLE);
  }
  const covers = await page
    .locator('img[src*="canterville-ghost-cover"]')
    .evaluateAll((els) => els.filter((el) => el.getBoundingClientRect().width > 0).length);
  expect(covers, `${where}: sample covers`).toBe(1);
  await expectNoDuplicateTitles(page, where);
}

/** Copy the empty shell must never show: the old Open project and Open .quire doors. */
async function expectNoOpenProjectCopy(page: Page, where: string) {
  const offenders = await page.evaluate(() => {
    const pattern = /Open project|Open \.quire/i;
    const visible = (el: Element) => {
      const r = el.getBoundingClientRect();
      const style = getComputedStyle(el);
      return r.width > 0 && r.height > 0 && style.visibility !== 'hidden' && style.display !== 'none';
    };
    const found: string[] = [];
    for (const el of document.querySelectorAll('body *')) {
      if (!visible(el)) continue;
      for (const attr of ['title', 'aria-label', 'data-q-tip']) {
        const value = el.getAttribute(attr) ?? '';
        if (pattern.test(value)) found.push(`${el.tagName} ${attr}="${value}"`);
      }
    }
    if (pattern.test((document.body as HTMLElement).innerText)) found.push('body text');
    return found;
  });
  expect(offenders, `retired copy on the empty shell (${where})`).toEqual([]);
}

interface Box {
  top: number;
  height: number;
}

async function shelfGeometry(page: Page) {
  return page.getByTestId('welcome-shelf-card').evaluate((grid) => {
    const box = (el: Element): Box => {
      const r = el.getBoundingClientRect();
      return { top: r.top, height: r.height };
    };
    return {
      covers: [...grid.querySelectorAll('[data-shelf-cover]')].map(box),
      cells: [...grid.querySelectorAll('[data-shelf-cell]')].map(box),
    };
  });
}

function spread(values: number[]): number {
  return values.length === 0 ? 0 : Math.max(...values) - Math.min(...values);
}

async function expectGridGeometry(page: Page, where: string) {
  const { covers, cells } = await shelfGeometry(page);
  expect(cells.length, `${where}: cells`).toBeGreaterThan(0);
  expect(cells.length, `${where}: at most four cells`).toBeLessThanOrEqual(4);
  const coverTop = spread(covers.map((c) => c.top));
  const coverHeight = spread(covers.map((c) => c.height));
  const cellHeight = spread(cells.map((c) => c.height));
  // Cells wrap to a new row on a phone, so cover tops only have to agree within a row.
  const rows = new Map<number, Box[]>();
  for (const c of covers) {
    const key = [...rows.keys()].find((k) => Math.abs(k - c.top) < 0.5);
    rows.set(key ?? c.top, [...(rows.get(key ?? c.top) ?? []), c]);
  }
  expect(coverHeight, `${where}: cover heights`).toBeLessThanOrEqual(0.5);
  expect(cellHeight, `${where}: cell heights`).toBeLessThanOrEqual(0.5);
  for (const row of rows.values()) {
    expect(spread(row.map((c) => c.top)), `${where}: cover tops within a row`).toBeLessThanOrEqual(0.5);
  }
  return { coverTop, coverHeight, cellHeight, rows: rows.size };
}

async function expectNoDuplicateTitles(page: Page, where: string) {
  const titles = await page
    .locator('[data-testid^="welcome-shelf-open-"], #landing-recovery-title')
    .evaluateAll((els) => els.map((el) => (el.textContent ?? '').trim()));
  expect(new Set(titles).size, `${where}: visible book titles ${JSON.stringify(titles)}`).toBe(titles.length);
}

test.describe('Studio landing bookshelf', () => {
  test('the Format Guide opens from search and protects Settings from shortcuts and file drops', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const id = (name: string) => page.getByTestId(name);
    const guide = id('welcome-format-guide');
    await page.keyboard.press('Control+k');
    await id('command-palette-input').fill('Format Guide');
    await id('command-palette-input').press('Enter');
    await expect(guide).toBeVisible();
    await expect(id('command-palette')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(guide).toHaveCount(0);

    await id('btn-settings').click();
    await openOptionsSection(page, 'help', 'settings-dialog');
    const button = id('settings-format-guide');
    await button.click();
    await expect(guide).toBeVisible();
    await page.keyboard.press('Control+k');
    await expect(id('command-palette')).toHaveCount(0);
    await dispatchFileDrag(page, 'welcome-format-guide', 'dragover', sampleDrop());
    await dispatchFileDrag(page, 'welcome-format-guide', 'drop', sampleDrop());
    await page.keyboard.press('Escape');
    await expect(guide).toHaveCount(0);
    await expect(button).toBeFocused();
    await expect(id('options-section-help')).toHaveAttribute('aria-selected', 'true');
    await page.keyboard.press('Escape');
    await expect(id('settings-dialog')).toHaveCount(0);
    await expect(id('welcome-dropzone')).toHaveAttribute('data-landing-state', 'first-visit');
  });

  test('one drop on the Import card starts exactly one import', async ({ page }, testInfo) => {
    // Browser: every import sends one worker command. Native: every import uploads one file.
    // Two handlers owning the drop (the card and the window) would each import the same
    // file, so either count would read 2.
    const native = isNative(testInfo.project.name);
    const importCommands = ['importManuscript', 'importManuscripts', 'importPdf', 'loadProjectArchive'];
    await page.addInitScript((methods) => {
      const w = window as unknown as { __importCommands: string[] };
      w.__importCommands = [];
      const original = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
        const method = (args[0] as { method?: string } | null)?.method;
        if (method && methods.includes(method)) w.__importCommands.push(method);
        return original.apply(this, args as Parameters<Worker['postMessage']>);
      };
    }, importCommands);
    let uploads = 0;
    page.on('request', (req) => {
      if (req.method() === 'POST' && new URL(req.url()).pathname === '/api/upload') uploads += 1;
    });

    await openStudio(page, DESKTOP);
    await dispatchFileDrag(page, 'welcome-import-file', 'dragenter', sampleDrop());
    await dispatchFileDrag(page, 'welcome-import-file', 'dragover', sampleDrop());
    await dispatchFileDrag(page, 'welcome-import-file', 'drop', sampleDrop());
    await expect(page.getByTestId('project-title')).toHaveText(SAMPLE_TITLE, { timeout: 30_000 });
    await waitForDraftSaved(page, SAMPLE_TITLE);

    const commands = await page.evaluate(() => (window as unknown as { __importCommands: string[] }).__importCommands);
    if (native) {
      expect(uploads).toBe(1);
    } else {
      expect(commands).toEqual(['importManuscript']);
    }
  });

  test('saved covers survive a reload and inline illustrations stay off the shelf', async ({ page }) => {
    await openStudio(page, DESKTOP);
    await saveBook(page, 'Illustrated', 1);
    await saveBook(page, 'Jacketed', 2, true);
    await page.reload();

    const cells = page.locator('[data-shelf-cell]');
    const cover = cells.filter({ hasText: 'Jacketed' }).locator('[data-shelf-cover] img');
    await expect(cover).toBeVisible();
    await expect(cover).toHaveJSProperty('naturalHeight', 460);
    await expect(cover).toHaveJSProperty('naturalWidth', 360);
    await expect(cells.filter({ hasText: 'Illustrated' }).locator('[data-shelf-cover]')).toContainText('Illustrated');
  });

  test('a dropped .quire archive opens its project', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const archive = await exportSampleQuire(page);
    await dispatchFileDrag(page, 'welcome-import-file', 'drop', [
      { name: 'sample.quire', mimeType: 'application/octet-stream', bytes: Array.from(archive) },
    ]);
    await expect(page.getByTestId('project-title')).toHaveText(SAMPLE_TITLE, { timeout: 30_000 });
  });

  for (const state of ['first visit', 'shelf'] as const) {
    test(`a file drag styles only the Import card (${state})`, async ({ page }, testInfo) => {
      await openStudio(page, DESKTOP);
      if (state === 'shelf') await seedShelf(page, testInfo.project.name, 1);

      const probe = () =>
        page.evaluate(() => {
          const active = [...document.querySelectorAll('[data-drop-active]')];
          const only = active[0];
          const style = only ? getComputedStyle(only) : null;
          const overlays = [...document.querySelectorAll('body *')].filter((el) => {
            const s = getComputedStyle(el);
            // The app shell is fixed and full size by design; an overlay never contains the cards.
            if (s.position !== 'fixed' || el.querySelector('[data-testid="welcome-import-file"]')) return false;
            const r = el.getBoundingClientRect();
            return r.width >= innerWidth * 0.9 && r.height >= innerHeight * 0.9;
          });
          return {
            activeCount: active.length,
            activeTestId: only?.getAttribute('data-testid') ?? null,
            attr: only?.getAttribute('data-drop-active') ?? null,
            borderTopStyle: style?.borderTopStyle ?? null,
            outlineStyle: style?.outlineStyle ?? null,
            boxShadow: style?.boxShadow ?? null,
            overlays: overlays.map((el) => `${el.tagName}.${el.className} ${el.getAttribute('data-testid') ?? ''}`),
          };
        });

      const resting = await probe();
      expect(resting.activeCount).toBe(0);

      await dispatchFileDrag(page, 'welcome-import-file', 'dragenter', sampleDrop());
      await dispatchFileDrag(page, 'welcome-import-file', 'dragover', sampleDrop());
      await expect.poll(async () => (await probe()).activeCount).toBe(1);
      const dragging = await probe();
      expect(dragging.activeTestId).toBe('welcome-import-file');
      expect(dragging.attr).toBe('true');
      expect(dragging.borderTopStyle).toBe('solid');
      expect(dragging.outlineStyle).toBe('none');
      expect(dragging.boxShadow).toBe('none');
      expect(dragging.overlays, 'no full-window overlay without a book').toEqual([]);

      await dispatchFileDrag(page, 'welcome-import-file', 'dragleave', sampleDrop());
      await expect.poll(async () => (await probe()).activeCount).toBe(0);
      const leftOver = await page.getByTestId('welcome-import-file').evaluate((el) => getComputedStyle(el).borderTopStyle);
      expect(leftOver).toBe('dashed');
    });
  }

  test('first visit centres its stage and keeps the pair equal and above the fold', async ({ page }, testInfo) => {
    for (const vp of [DESKTOP, COMPACT]) {
      await openStudio(page, vp);
      const m = await page.getByTestId('welcome-stage').evaluate((stage) => {
        const root = document.querySelector('[data-testid="welcome-dropzone"]') as HTMLElement;
        const s = stage.getBoundingClientRect();
        const r = root.getBoundingClientRect();
        const cards = [...document.querySelectorAll('[data-first-visit-card]')].map((c) => c.getBoundingClientRect());
        return {
          left: s.left - r.left - root.clientLeft,
          right: r.left + root.clientLeft + root.clientWidth - s.right,
          top: s.top - r.top,
          bottom: r.bottom - s.bottom,
          cards: cards.map((c) => ({ height: c.height, bottom: c.bottom })),
          innerHeight: innerHeight,
        };
      });
      const where = `${vp.width}x${vp.height}`;
      testInfo.annotations.push({ type: 'geometry', description: `${where}: ${JSON.stringify(m)}` });
      expect(Math.abs(m.left - m.right), `${where}: stage margins ${m.left}/${m.right}`).toBeLessThanOrEqual(2);
      expect(Math.abs(m.top - m.bottom), `${where}: stage margins ${m.top}/${m.bottom}`).toBeLessThanOrEqual(2);
      expect(m.cards).toHaveLength(2);
      expect(Math.abs(m.cards[0]!.height - m.cards[1]!.height), `${where}: card heights`).toBeLessThanOrEqual(0.5);
      for (const c of m.cards) expect(c.bottom, `${where}: above the fold`).toBeLessThanOrEqual(m.innerHeight);
    }

    await openStudio(page, PHONE);
    const [first, second] = await page
      .locator('[data-first-visit-card]')
      .evaluateAll((els) => els.map((el) => ({ id: el.getAttribute('data-testid'), ...el.getBoundingClientRect().toJSON() })));
    expect(first!.id).toBe('welcome-import-file');
    expect(second!.y).toBeGreaterThanOrEqual(first!.y + first!.height - 1);
  });

  test('long titles and author names stay on the paper while the shelf button keeps the full title', async ({
    page,
  }, testInfo) => {
    await openStudio(page, DESKTOP);
    const title = 'A Pocket Guide to the Arts of the Bindery and the Illustrated Book';
    const author = 'AnAuthorWithAnUnusuallyLongUnbrokenSurname';
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'bindery.epub',
      mimeType: 'application/epub+zip',
      buffer: buildSampleEpub({ title, author, chapters: 1, paragraphsPerChapter: 3 }),
    });
    await expect(page.getByTestId('project-title')).toHaveText(title);
    if (isNative(testInfo.project.name)) {
      await openTab(page, 'file');
      await page.getByTestId('ribbon-open-bookshelf').click();
      await page.getByTestId('bookshelf-save-btn').click();
      await expect(page.locator('[data-testid^="bookshelf-entry-"]')).toHaveCount(1);
      await page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close' }).click();
    } else {
      await waitForDraftSaved(page, title);
    }
    await page.reload();
    const shelf = page.getByTestId('welcome-shelf-card');
    await expect(shelf.getByRole('button', { name: title, exact: true })).toBeVisible();
    const leaf = shelf.locator('[data-shelf-cover] > div').filter({ hasText: title });
    await expect(leaf).toBeVisible();
    for (const viewport of [DESKTOP, TABLET, SMALL_PHONE]) {
      await page.setViewportSize(viewport);
      const outside = await leaf.evaluate((paper) =>
        [paper, ...paper.children]
          .filter((el) => {
            const bounds = el.parentElement!.getBoundingClientRect();
            const r = el.getBoundingClientRect();
            return r.top < bounds.top || r.bottom > bounds.bottom || r.left < bounds.left || r.right > bounds.right;
          })
          .map((el) => el.textContent),
      );
      expect(outside, `cover at ${viewport.width}px`).toEqual([]);
    }
  });

  test('similar editions retain both ends and reveal their full names on the shelf and in the header', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const editions = ['East', 'West'];
    const titles = editions.map((edition) =>
      `Records of the island survey, lighthouse and harbour observations, winter edition ${edition}`,
    );
    for (const [i, title] of titles.entries()) await saveBook(page, title, i + 1, true);
    const cards = page.locator('[data-testid^="welcome-shelf-open-"]');
    for (const viewport of [DESKTOP, PHONE]) {
      await page.setViewportSize(viewport);
      for (const [i, title] of titles.entries()) {
        const card = cards.filter({ hasText: title });
        await expect(card).toHaveAccessibleName(title);
        await expect(card.locator('[data-display]')).toHaveAttribute('data-display', new RegExp(`^R.*….*${editions[i]}$`));
      }
    }
    await cards.first().press('Tab');
    const card = cards.nth(1);
    await expect(card).toBeFocused();
    const title = (await card.textContent())!;
    const tip = page.getByTestId('hover-tooltip');
    await expect(tip).toHaveText(title);
    await page.keyboard.press('Enter');
    const header = page.getByTestId('project-title');
    await expect(header).toHaveText(title);
    await page.getByTestId('toggle-left-pane').press('Tab');
    await expect(header.locator(':focus')).toHaveText(title);
    await expect(tip).toHaveText(title);
  });

  test('a focused shelf label reveals its title only when it starts overflowing', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const title = 'Observations at sunrise';
    await saveBook(page, title, 1);
    const card = page.getByRole('button', { name: title, exact: true });
    const shortened = card.locator('[data-display]');
    const tip = page.getByTestId('hover-tooltip');
    // Keep the pointer off the cards as the grid moves under keyboard focus.
    await page.mouse.move(1, 1);
    for (const dismiss of [true, false]) {
      await page.setViewportSize(DESKTOP);
      await card.press('Shift+Tab');
      await page.keyboard.press('Tab');
      await expect(card).toBeFocused();
      await expect(shortened).toHaveCount(0);
      await expect(tip).toBeHidden();
      if (dismiss) await page.keyboard.press('Escape');

      for (const viewport of [SMALL_PHONE, DESKTOP, SMALL_PHONE]) {
        await page.setViewportSize(viewport);
        await expect(card).toBeFocused();
        const narrow = viewport === SMALL_PHONE;
        await expect(shortened).toBeVisible({ visible: narrow });
        if (narrow && !dismiss) await expect(tip).toHaveText(title);
        else await expect(tip).toBeHidden();
      }
    }
  });

  test('a focused shelf label keeps its tooltip anchored when the title stays truncated on resize', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const title = 'Observations at sunrise on the eastern shore of the Atlantic';
    await saveBook(page, title, 1);
    const card = page.getByRole('button', { name: title, exact: true });
    const label = card.locator('[data-q-slot="filename"]');
    const tip = page.getByTestId('hover-tooltip');
    await page.mouse.move(1, 1);
    await card.press('Shift+Tab');
    await page.keyboard.press('Tab');

    for (const viewport of [DESKTOP, COMPACT, DESKTOP]) {
      await page.setViewportSize(viewport);
      await expect(card).toBeFocused();
      await expect(label).toHaveAttribute('data-q-tip', title);
      await expect(tip).toHaveText(title);
      await expect(tip).toBeInViewport({ ratio: 1 });
      await expect.poll(async () => {
        const box = (await label.boundingBox())!;
        const hint = (await tip.boundingBox())!;
        return Math.abs(box.x + box.width / 2 - hint.x - hint.width / 2);
      }).toBeLessThanOrEqual(1);
    }
    await page.keyboard.press('Escape');
    await page.setViewportSize(COMPACT);
    await settleRibbon(page);
    await expect(tip).toBeHidden();
  });

  test('chapter rows reveal the original title without adding a tab stop or hiding a distinguishing word', async ({ page }) => {
    await openStudio(page, DESKTOP);
    const sides = ['East', 'West'];
    const chapters = sides.map((side) =>
      `Longitudinal readings from the ${side} breakwater during the winter tidal survey`,
    );
    const last = 'Supplementary observations from the Atlantic coast, appendix B';
    const headings = [...chapters, ...Array.from({ length: 30 }, (_, i) => `Note ${i + 1}`), last];
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'Coast.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(headings.map((title) => `# ${title}\n\nObservation.\n`).join('\n')),
    });
    const rows = page.getByRole('treeitem');
    await expect(rows.first()).toHaveAttribute('aria-setsize', String(headings.length));
    for (const [i, title] of chapters.entries()) {
      const row = rows.nth(i);
      await expect(row).toHaveAccessibleName(title);
      const label = row.locator('[data-q-slot="filename"]');
      await expect(label).toHaveText(title);
      await expect(label).not.toHaveAttribute('tabindex');
      await expect(label.locator('[data-display]')).toHaveAttribute('data-display', new RegExp(sides[i]));
    }
    await rows.first().press('ArrowDown');
    await expect(rows.nth(1)).toBeFocused();
    await expect(page.getByTestId('hover-tooltip')).toHaveText(chapters[1]);
    await page.keyboard.press('ArrowDown');
    await expect(rows.nth(2)).toBeFocused();
    await expect(rows.nth(2).locator('[data-display]')).toHaveCount(0);
    await expect(page.getByTestId('hover-tooltip')).toBeHidden();
    await page.keyboard.press('End');
    await expect(page.getByRole('treeitem', { name: last })).toBeFocused();
    await expect(page.getByTestId('hover-tooltip')).toHaveText(last);
    await page.getByTestId('left-pane-scroll').evaluate((pane) => { pane.scrollTop = 0; });
    await expect(page.getByTestId('hover-tooltip')).toBeHidden();
  });

  test('shelf cells and covers share one geometry in every shelf state and width', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const native = isNative(testInfo.project.name);
    const ids = await seedShelf(page, testInfo.project.name, native ? 4 : 12);
    expect(ids.length).toBeGreaterThan(0);

    const states: Array<{ name: string; record: { bookId: string; step: number; status: 'active' | 'done' } | null }> = [
      { name: 'books and view all', record: null },
      { name: 'active tutorial', record: { bookId: 'missing-book', step: 3, status: 'active' } },
      { name: 'finished tutorial', record: { bookId: ids[0]!, step: TUTORIAL_STEPS, status: 'done' } },
    ];
    for (const state of states) {
      if (state.record) await writeTutorialRecord(page, state.record);
      else {
        await page.evaluate((key) => window.localStorage.removeItem(key), TUTORIAL_KEY);
        await page.reload();
        await expect(page.getByTestId('welcome-shelf-card')).toBeVisible();
      }
      for (const vp of [DESKTOP, COMPACT, PHONE]) {
        await page.setViewportSize(vp);
        const where = `${state.name} @ ${vp.width}`;
        const g = await expectGridGeometry(page, where);
        testInfo.annotations.push({ type: 'geometry', description: `${where}: ${JSON.stringify(g)}` });
      }
    }
  });

  test('a book appears once: the tutorial card, the finished tutorial and the shelf never repeat it', async ({
    page,
  }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 2);
    const cover = page.locator('img[src*="canterville-ghost-cover"]');
    const visibleCovers = () => cover.evaluateAll((els) => els.filter((el) => el.getBoundingClientRect().width > 0).length);

    await expectNoDuplicateTitles(page, 'plain shelf');
    await expect(cover).toHaveCount(0);

    // Active: the tutorial card stands in for its book, which leaves the grid.
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 4, status: 'active' });
    await expect(page.getByTestId(`welcome-shelf-open-${ids[0]!}`)).toHaveCount(0);
    await expect(page.getByTestId(`welcome-shelf-open-${ids[1]!}`)).toBeVisible();
    await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(1);
    expect(await visibleCovers()).toBe(1);
    await expectNoDuplicateTitles(page, 'active tutorial');

    // Done: the book is a normal entry that keeps the sample cover, and no tutorial card remains.
    await writeTutorialRecord(page, { bookId: ids[0]!, step: TUTORIAL_STEPS, status: 'done' });
    await expect(page.getByTestId(`welcome-shelf-open-${ids[0]!}`)).toBeVisible();
    await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(0);
    expect(await visibleCovers()).toBe(1);
    await expectNoDuplicateTitles(page, 'finished tutorial');
  });

  test('a recovered draft shows in its bar once and not again in the grid', async ({ page }, testInfo) => {
    test.skip(!isNative(testInfo.project.name), 'Only Local Native surfaces an unsaved draft as a recovery bar');
    await openStudio(page, DESKTOP);
    const title = 'FortyThousandLeaguesUnderTheSeaOrTheTalesOfALonelySailorInTheWrongBoat';
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'unsaved.epub',
      mimeType: 'application/epub+zip',
      buffer: buildSampleEpub({ title, chapters: 1, paragraphsPerChapter: 3 }),
    });
    await expect(page.getByTestId('project-title')).toHaveText(title, { timeout: 30_000 });
    await waitForDraftSaved(page, title);
    await page.reload();

    await expect(page.getByTestId('draft-recovery-banner')).toHaveCount(1);
    await expect(page.getByTestId('btn-restore-draft')).toBeVisible();
    await expect(page.getByTestId('btn-discard-draft')).toBeVisible();
    await expect(page.locator('[data-testid^="welcome-shelf-open-"]').filter({ hasText: title })).toHaveCount(0);
    await expectNoDuplicateTitles(page, 'recovered draft');
    await expectNoOpenProjectCopy(page, 'recovered draft');
    await page.setViewportSize(SMALL_PHONE);
    const recovered = page.locator('#landing-recovery-title');
    await expect(recovered).toHaveText(title);
    expect(await recovered.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  });

  test('the empty shell never offers Open project or Open .quire', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    await expectNoOpenProjectCopy(page, 'first visit');
    await seedShelf(page, testInfo.project.name, 2);
    await expectNoOpenProjectCopy(page, 'shelf');
    const ids = await page
      .locator('[data-testid^="welcome-shelf-open-"]')
      .evaluateAll((els) => els.map((el) => el.getAttribute('data-testid')!.replace('welcome-shelf-open-', '')));
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 2, status: 'active' });
    await expectNoOpenProjectCopy(page, 'active tutorial');
  });

  test('tutorial controls and the format guide keep their visible text in their accessible name', async ({
    page,
  }, testInfo) => {
    const nameHoldsText = (testId: string) =>
      page.getByTestId(testId).evaluate((el) => {
        const visible = ((el as HTMLElement).innerText ?? '').trim().toLowerCase();
        const name = (el.getAttribute('aria-label') ?? (el as HTMLElement).innerText ?? '').trim().toLowerCase();
        return { visible, name };
      });
    const expectNameHoldsText = async (testId: string, where: string) => {
      const { visible, name } = await nameHoldsText(testId);
      expect(name.length, `${where} ${testId}: accessible name`).toBeGreaterThan(0);
      expect(name, `${where} ${testId}: name contains "${visible}"`).toContain(visible);
    };

    const expectTutorialFits = async (locale: string) => {
      for (const viewport of [SMALL_PHONE, NARROW_TABLET, TABLET, COMPACT]) {
        await page.setViewportSize(viewport);
        const clipped = await page.getByTestId('welcome-tutorial-card').evaluate((card) =>
          [...card.querySelectorAll<HTMLElement>('span, p, button')]
            .filter((el) => el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1)
            .map((el) => el.textContent),
        );
        expect(clipped, `${locale}: tutorial text at ${viewport.width}px`).toEqual([]);
      }
    };

    await openStudio(page, DESKTOP);
    for (const { code: locale } of SUPPORTED_LOCALES) {
      await page.evaluate((l) => window.localStorage.setItem('quire.locale', l), locale);
      await page.reload();
      await expect(page.getByTestId('welcome-format-guide-toggle')).toBeVisible();
      await expectNameHoldsText('welcome-format-guide-toggle', locale);
      const picker = page.getByTestId('input-import-file');
      await expect(page.getByTestId('welcome-import-file')).toHaveAccessibleName((await picker.getAttribute('aria-label'))!);
      await expectTutorialFits(locale);
    }
    await page.evaluate(() => window.localStorage.removeItem('quire.locale'));

    // The format guide dialog names .quire, closes on Escape and hands focus back.
    await page.reload();
    const toggle = page.getByTestId('welcome-format-guide-toggle');
    await toggle.click();
    await expect(page.getByTestId('welcome-format-guide')).toContainText('.quire');
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('welcome-format-guide')).toHaveCount(0);
    await expect(toggle).toBeFocused();

    const ids = await seedShelf(page, testInfo.project.name, 2);
    for (const { code: locale } of SUPPORTED_LOCALES) {
      await page.evaluate((l) => window.localStorage.setItem('quire.locale', l), locale);
      await writeTutorialRecord(page, { bookId: ids[0]!, step: 3, status: 'active' });
      await expectNameHoldsText('welcome-tutorial-resume', locale);
      await expectNameHoldsText('welcome-tutorial-restart', locale);
      await expectNameHoldsText('welcome-tutorial-remove', locale);
      await expectTutorialFits(locale);
    }
  });

  test('Restart asks first and Escape leaves the tutorial record untouched', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 1);
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 5, status: 'active' });
    const before = await page.evaluate((key) => window.localStorage.getItem(key), TUTORIAL_KEY);

    await page.getByTestId('welcome-tutorial-restart').click();
    await expect(page.getByTestId('tutorial-confirm-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('tutorial-confirm-dialog')).toHaveCount(0);
    await expect(page.getByTestId('welcome-tutorial-resume')).toBeVisible();
    expect(await page.evaluate((key) => window.localStorage.getItem(key), TUTORIAL_KEY)).toBe(before);
  });

  test('an empty shelf shows the first-visit pair again after a finished tutorial', async ({ page }) => {
    await openStudio(page, DESKTOP);
    await writeTutorialRecord(page, { bookId: '', step: TUTORIAL_STEPS, status: 'done' });
    await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'first-visit');
    await expect(page.locator('[data-first-visit-card]')).toHaveCount(2);
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1', { timeout: 30_000 });
  });

  test('Remove tutorial asks first, then clears the progress and keeps the other books', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 2);
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 2, status: 'active' });
    const remove = page.getByTestId('welcome-tutorial-remove');

    await remove.click();
    await expect(page.getByTestId('tutorial-remove-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('tutorial-remove-dialog')).toHaveCount(0);
    await expect(remove).toBeFocused();

    await remove.click();
    await page.getByTestId('confirm-remove-tutorial').click();
    await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(0);
    await expect(page.getByTestId(`welcome-shelf-open-${ids[1]!}`)).toBeVisible();
    // A book saved to the native library belongs to the user. The browser's sample copy is the tutorial's.
    await expect(page.getByTestId(`welcome-shelf-open-${ids[0]!}`)).toHaveCount(isNative(testInfo.project.name) ? 1 : 0);
    expect(await page.evaluate((key) => window.localStorage.getItem(key), TUTORIAL_KEY)).toBeNull();
  });

  test('a stale removal explains the conflict and keeps a tutorial finished in another tab', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const [bookId] = await seedShelf(page, testInfo.project.name, 1);
    await writeTutorialRecord(page, { bookId, step: 2, status: 'active' });
    await page.getByTestId('welcome-tutorial-remove').click();
    const confirm = page.getByTestId('confirm-remove-tutorial');
    await expect(confirm).toBeVisible();

    const other = await page.context().newPage();
    try {
      await other.goto(page.url());
      await writeTutorialRecord(other, { bookId, step: TUTORIAL_STEPS, status: 'done' });
    } finally {
      await other.close();
    }
    await confirm.click();
    await expect(page.getByTestId('toast-stack')).toContainText('tutorial changed in another tab');
    await expect(page.getByTestId('tutorial-remove-dialog')).toHaveCount(0);
    await expect(page.getByTestId(`welcome-shelf-open-${bookId}`)).toBeVisible();
    await page.reload();
    await expect(page.getByTestId(`welcome-shelf-open-${bookId}`)).toBeVisible();
    await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(0);
  });

  test('Continue reopens the tutorial where it stopped', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 1);
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 3, status: 'active' });
    await page.getByTestId('welcome-tutorial-resume').click();
    await expect(page.getByTestId('project-title')).toBeVisible({ timeout: 30_000 });
    // The attribute is 1-based, like the record's step.
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '3');
    await expect(page.getByTestId('tutorial-step-button')).toHaveText(`Step 3 of ${TUTORIAL_STEPS}`);
  });

  test('?tutorial=1 resumes an active tutorial on its own book at its step, asking nothing', async ({
    page,
  }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 1);
    await writeTutorialRecord(page, { bookId: ids[0]!, step: 3, status: 'active' });

    await page.goto('/studio?tutorial=1');
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '3', { timeout: 30_000 });
    // The seeded book opened, not a fresh copy of the sample.
    await expect(page.getByTestId('project-title')).not.toHaveText(TUTORIAL_TITLE);
    await expect(page.getByTestId('tutorial-confirm-dialog')).toHaveCount(0);
    expect(new URL(page.url()).search).toBe('');
    const stored = await page.evaluate((key) => JSON.parse(window.localStorage.getItem(key) ?? 'null'), TUTORIAL_KEY);
    expect(stored).toMatchObject({ status: 'active', step: 3, bookId: ids[0] });

    await closeBookToShelf(page);
    await expect(page.getByTestId('welcome-tutorial-resume')).toBeVisible();
    await expect(page.getByTestId('welcome-tutorial-card')).toHaveCount(1);
  });

  test('?tutorial=1 asks before a fresh tutorial replaces a finished tutorial book', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    const ids = await seedShelf(page, testInfo.project.name, 1);
    await writeTutorialRecord(page, { bookId: ids[0]!, step: TUTORIAL_STEPS, status: 'done' });
    const before = await page.evaluate((key) => window.localStorage.getItem(key), TUTORIAL_KEY);

    await page.goto('/studio?tutorial=1');
    await expect(page.getByTestId('tutorial-confirm-dialog')).toBeVisible({ timeout: 30_000 });
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('tutorial-confirm-dialog')).toHaveCount(0);
    await expect(page.getByTestId(`welcome-shelf-open-${ids[0]!}`)).toBeVisible();
    expect(await page.evaluate((key) => window.localStorage.getItem(key), TUTORIAL_KEY)).toBe(before);
  });

  test('Restart replaces the working tutorial and keeps explicit native saves', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText(TUTORIAL_TITLE, { timeout: 30_000 });
    await keepTutorialBook(page, testInfo.project.name);
    await closeBookToShelf(page);
    await expectOneTutorialBook(page, 'after the first run');
    const priorNativeId = isNative(testInfo.project.name)
      ? await page.evaluate((key) => JSON.parse(window.localStorage.getItem(key)!).bookId as string, TUTORIAL_KEY)
      : undefined;
    if (isNative(testInfo.project.name)) expect(priorNativeId).toBeTruthy();

    await page.getByTestId('welcome-tutorial-restart').click();
    await page.getByTestId('confirm-open-tutorial').click();
    await expect(page.getByTestId('project-title')).toHaveText(TUTORIAL_TITLE, { timeout: 30_000 });
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
    await expect(page.getByTestId('tutorial-dock')).toBeVisible();
    await keepTutorialBook(page, testInfo.project.name, priorNativeId ? 2 : 1);
    await closeBookToShelf(page);
    await expectOneTutorialBook(page, 'after Restart', priorNativeId);

    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
    await expectOneTutorialBook(page, 'after reload', priorNativeId);
    if (!isNative(testInfo.project.name)) {
      const stored = (await readDraftMetas(page)).filter((m) => m.title === TUTORIAL_TITLE);
      expect(stored, 'browser shelf copies of the tutorial book').toHaveLength(1);
    }
  });

  test('Local Native brings an unsaved tutorial back as its card and Continue resumes at its step', async ({
    page,
  }, testInfo) => {
    test.skip(!isNative(testInfo.project.name), 'Only Local Native keeps an unsaved book as a recovery draft');
    await openStudio(page, DESKTOP);
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText(TUTORIAL_TITLE, { timeout: 30_000 });
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '1');
    await beginFirstLesson(page);
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '3');
    await waitForDraftSaved(page, TUTORIAL_TITLE);

    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
    await expectOneTutorialBook(page, 'relaunch with an unsaved tutorial');

    await page.getByTestId('welcome-tutorial-resume').click();
    await expect(page.getByTestId('project-title')).toHaveText(TUTORIAL_TITLE, { timeout: 30_000 });
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '3');
    await expect(page.getByTestId('tutorial-step-button')).toHaveText(`Step 3 of ${TUTORIAL_STEPS}`);
  });

  test('the empty shell header holds the runtime-specific control and no book chrome', async ({ page }, testInfo) => {
    await openStudio(page, DESKTOP);
    await expect(page.getByTestId('top-bar')).toHaveAttribute('data-empty-shell', '');
    if (isNative(testInfo.project.name)) {
      await expect(page.getByTestId('btn-quit-native')).toBeVisible();
      await expect(page.getByTestId('welcome-back-to-overview')).toHaveCount(0);
    } else {
      await expect(page.getByTestId('welcome-back-to-overview')).toBeVisible();
      await expect(page.getByTestId('btn-quit-native')).toHaveCount(0);
    }
    await expect(page.getByTestId('ribbon-tab-file')).toHaveCount(0);
    await expect(page.getByTestId('status-bar')).toHaveCount(0);
  });

  test('the first visit and the shelf pass the layout audit at desktop and phone width', async ({ page }, testInfo) => {
    const expectClean = async (where: string) => {
      const report = await auditLayout(page);
      expect(report.clippedControls, `${where}: clipped`).toEqual([]);
      expect(report.horizontalOverflows, `${where}: overflow`).toEqual([]);
      expect(report.overlappingControls, `${where}: overlaps`).toEqual([]);
      expect(report.occludedControls, `${where}: occluded`).toEqual([]);
      expect(report.contrastIssues, `${where}: contrast`).toEqual([]);
      expect(report.offCentreControls, `${where}: alignment`).toEqual([]);
    };
    await openStudio(page, DESKTOP);
    const viewports = [DESKTOP, COMPACT, TABLET, NARROW_TABLET, PHONE, SMALL_PHONE];
    for (const vp of viewports) {
      await page.setViewportSize(vp);
      await expectClean(`first visit @ ${vp.width}`);
      await expect(page.getByTestId('welcome-tutorial-book')).toBeInViewport({ ratio: 1 });
    }
    await page.setViewportSize(DESKTOP);
    await seedShelf(page, testInfo.project.name, 2);
    const button = page.getByTestId('welcome-format-guide-toggle');
    const guide = page.getByTestId('welcome-format-guide');
    for (const { code: locale } of SUPPORTED_LOCALES) {
      await page.evaluate((l) => localStorage.setItem('quire.locale', l), locale);
      await page.reload();
      await expect(page.getByTestId('welcome-dropzone')).toHaveAttribute('data-landing-state', 'shelf');
      for (const vp of viewports) {
        await page.setViewportSize(vp);
        await expect(button).toBeInViewport({ ratio: 1 });
        const count = page.getByTestId('welcome-shelf-usage');
        expect(await count.evaluate((el) => el.scrollWidth - el.clientWidth), `${locale} count @ ${vp.width}`).toBeLessThanOrEqual(1);
        await expectClean(`${locale} shelf @ ${vp.width}`);
      }
      await page.setViewportSize(PHONE);
      await button.click();
      await expect(guide).toBeVisible();
      await expect(guide).toContainText('.docx');
      await expect(guide).toContainText('Typst');
      await page.keyboard.press('Escape');
      await expect(guide).toHaveCount(0);
      await expect(button).toBeFocused();
      await expectBackLayerReleased(page);
    }
  });

  for (const [vp, touch] of [[DESKTOP, false], [PHONE, true]] as const) {
    test.describe(`${touch ? 'touch' : 'pointer'} at ${vp.width}x${vp.height}`, () => {
      test.use({ hasTouch: touch });

      test('with no book open, Library opens Fonts & Ornaments and closes back to the welcome screen', async ({ page }) => {
        await openStudio(page, vp);
        const library = page.getByTestId('welcome-library');
        await expect(library).toBeInViewport({ ratio: 1 });
        await (touch ? library.tap() : library.click());
        const dialog = page.getByTestId('assets-dialog');
        await expect(dialog).toBeVisible();
        await settleAnimations(page);
        const report = await auditLayout(page);
        expect(report.clippedControls, 'clipped').toEqual([]);
        expect(report.horizontalOverflows, 'overflow').toEqual([]);
        expect(report.overlappingControls, 'overlaps').toEqual([]);
        expect(report.occludedControls, 'occluded').toEqual([]);
        expect(report.contrastIssues, 'contrast').toEqual([]);
        const close = dialog.getByRole('button', { name: 'Close', exact: true }).last();
        await (touch ? close.tap() : close.click());
        await expect(dialog).toBeHidden();
        await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
        await expect(library).toBeFocused();
      });
    });
  }
});
