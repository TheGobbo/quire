import type { PreviewChapterArgs, SetTypographyArgs } from '../src/client/generated/core';
import { buildSampleEpub, buildSamplePng, buildZip, extractZipEntries } from './fixtures';
import {
  chooseExport,
  closeTutorialGuide,
  dismissVisibleNotices,
  importEpubFromWelcome,
  openOptionsSection,
  openPagePaper,
  openStudio,
  openTab,
  readDownloadBuffer,
  startTutorialFromWelcome,
} from './helpers';
import { expect, type Locator, type Page, test } from './test';

/**
 * Picks a replacement image one byte over the image asset limit (64 MiB, `MAX_IMAGE_ASSET_BYTES`),
 * which the Illustrations dialog refuses with a notice while it stays open.
 */
async function raiseImageTooLargeNotice(page: Page): Promise<void> {
  await page.getByTestId('image-replace-file-input').evaluate((input: HTMLInputElement) => {
    const files = new DataTransfer();
    files.items.add(new File([new Uint8Array(64 * 1024 * 1024 + 1)], 'too-large.png', { type: 'image/png' }));
    input.files = files.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

// Intercept one matching preview or artwork change, then restore the transport.
type HeldPageWrite = Window & { releasePageWrite?: () => Promise<void> };

async function interceptBookPageRequest(page: Page, kind: 'page' | 'impact' | 'frame' | 'preview') {
  await page.evaluate((kind) => {
    type Command = {
      preview_chapter?: Pick<PreviewChapterArgs, 'page_kind'>;
      set_typography?: Partial<Pick<SetTypographyArgs, 'dry_run' | 'patch'>>;
    };
    const matches = (cmd: Command | undefined, preview: boolean) =>
      kind === 'page' ? cmd?.preview_chapter?.page_kind === 'end_page'
        : kind === 'impact' ? cmd?.set_typography?.dry_run
        : kind === 'preview' ? preview
        : !cmd?.set_typography?.dry_run && cmd?.set_typography?.patch?.title_page_framing;
    if (document.querySelector('[data-quire-runtime="local_native"]')) {
      const send = window.fetch;
      window.fetch = async (...args) => {
        const [input, init] = args;
        if (typeof input !== 'string') return send(...args);
        const url = new URL(input, location.href);
        const params = url.pathname === '/mcp' && typeof init?.body === 'string'
          ? JSON.parse(init.body).params : undefined;
        const preview = url.pathname === '/api/asset' && url.searchParams.get('preview') === '1';
        if (!matches(params && { [params.name]: params.arguments }, preview)) return send(...args);
        window.fetch = send;
        if (kind === 'page' || kind === 'impact') throw new Error('Preview refused');
        return new Promise<Response>((deliver) => {
          (window as HeldPageWrite).releasePageWrite = async () => {
            const response = await send(...args);
            if (!response.ok) throw new Error(`Unexpected preview response: ${response.status}`);
            // Wait for the client to consume the real payload before stepping the debounce clock.
            const read = kind === 'frame' ? 'json' : 'arrayBuffer';
            const consume = response[read].bind(response);
            await new Promise<void>((consumed) => {
              response[read] = () => consume().finally(consumed);
              deliver(response);
            });
          };
        });
      };
      return;
    }
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      const msg = args[0] as { id: number; method: string; args: Command[] };
      const cmd = msg.method === 'command' ? msg.args[0] : undefined;
      const match = matches(cmd, msg.method === 'getAssetPreview');
      const send = () => post.apply(this, args as Parameters<Worker['postMessage']>);
      if (!match) return send();
      Worker.prototype.postMessage = post;
      if (kind === 'frame' || kind === 'preview') {
        (window as HeldPageWrite).releasePageWrite = () => new Promise<void>((resolve) => {
          const onReply = (event: MessageEvent) => {
            if (event.data.id !== msg.id) return;
            this.removeEventListener('message', onReply);
            resolve();
          };
          this.addEventListener('message', onReply);
          send();
        });
      } else {
        queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', {
          data: { id: msg.id, ok: false, error: 'Preview refused', errorCode: 'internal' },
        })));
      }
    };
  }, kind);
}

test('Book Pages shows only the requested preview and keeps newer artwork steps through late replies', async ({ page }) => {
  await openStudio(page);
  const title = 'Page revisions';
  await importEpubFromWelcome(page, 'pages.epub', buildSampleEpub({ title }), title);
  await openTab(page, 'design');
  await page.getByTestId('btn-more-typeset-options').click();
  await openOptionsSection(page, 'pages');
  await page.getByTestId('book-options-customize-pages').click();
  const image = page.getByTestId('book-pages-stage-paper').locator('img');
  await expect(image).toBeVisible();
  const titleImage = await image.getAttribute('src');
  await interceptBookPageRequest(page, 'page');
  await page.getByTestId('book-pages-card-end').click();
  const error = page.getByTestId('book-pages-preview-error');
  await expect(error.getByRole('alert')).toBeVisible();
  await expect(image).toHaveCount(0);
  await error.getByRole('button').click();
  await expect(image).toBeVisible();
  await expect(image).not.toHaveAttribute('src', titleImage!);

  await page.getByTestId('book-pages-add-btn').click();
  const impact = page.getByTestId('book-pages-add-impact');
  await expect(impact).toContainText(/\d/);
  await interceptBookPageRequest(page, 'impact');
  await page.getByTestId('book-pages-add-kind-epigraph').click();
  await expect(impact.getByRole('alert')).toBeVisible();
  await expect(impact).not.toContainText(/\d/);
  await page.getByTestId('book-pages-add-popover').getByRole('button', { name: 'Cancel' }).click();

  await page.getByTestId('book-pages-card-title').click();
  await page.getByTestId('page-design-file-input').setInputFiles({
    name: 'page.png', mimeType: 'image/png', buffer: buildSamplePng(800, 400),
  });
  const frame = page.getByTestId('book-pages-artwork-frame');
  await expect(frame).toBeVisible();
  await interceptBookPageRequest(page, 'frame');
  await frame.press('=');
  await page.waitForFunction(() => Boolean((window as HeldPageWrite).releasePageWrite));
  // Freeze the second step's debounce so its own save cannot conceal a stale reply.
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  await frame.press('=');
  const zoom = page.getByTestId('page-design-scale-input');
  await expect(zoom).toHaveValue('102');
  const width = (await frame.boundingBox())!.width;
  await page.evaluate(() => (window as HeldPageWrite).releasePageWrite!());
  await page.clock.runFor(64);
  expect(await zoom.inputValue()).toBe('102');
  expect((await frame.boundingBox())!.width).toBe(width);

  // Opening another page before the debounce expires must save the step on its original artwork.
  await page.getByTestId('book-pages-add-btn').click();
  await page.getByTestId('book-pages-add-confirm').click();
  await expect(page.getByTestId('page-design-added-text')).toBeVisible();
  await page.clock.runFor(350);
  await page.clock.resume();
  await page.getByTestId('book-pages-card-title').click();
  await page.getByTestId('book-pages-tab-artwork').click();
  await expect(zoom).toHaveValue('102');
});

// Keep the picked file real and release its read after a newer edit has reached the page.
async function holdPageArtwork(page: Page, name: string, overwrite = false) {
  type ReaderWindow = Window & { finishArtworkRead?: () => void };
  await page.evaluate((filename) => {
    const read = File.prototype.arrayBuffer;
    File.prototype.arrayBuffer = async function () {
      if (this.name === filename) {
        File.prototype.arrayBuffer = read;
        await new Promise<void>((resolve) => { (window as ReaderWindow).finishArtworkRead = resolve; });
      }
      return read.call(this);
    };
  }, name);
  const upload = page.getByTestId('page-design-upload-btn');
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), upload.click()]);
  await chooser.setFiles({ name, mimeType: 'image/png', buffer: buildSamplePng(overwrite ? 293 : 509, 167) });
  if (overwrite) await page.getByTestId('confirm-page-design-overwrite').click();
  await page.waitForFunction(() => (window as ReaderWindow).finishArtworkRead !== undefined);
  return async () => {
    await page.evaluate(() => {
      (window as ReaderWindow).finishArtworkRead!();
      delete (window as ReaderWindow).finishArtworkRead;
    });
    await expect(upload).toBeEnabled();
  };
}

test('a same-name page replacement preserves the old image without offering stale pan controls', async ({ page }) => {
  const id = (testId: string) => page.getByTestId(testId);
  await openStudio(page);
  await importEpubFromWelcome(page, 'pages.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await id('ribbon-tab-design').click();
  await id('ribbon-book-pages').click();
  await id('book-pages-tab-artwork').click();
  const image = id('book-pages-stage-paper').locator('img');
  const frame = id('book-pages-artwork-frame');
  const y = id('page-design-offset-y-input');
  const spinner = id('preview-pending-spinner');
  const upload = await holdPageArtwork(page, 'first.png');
  await interceptBookPageRequest(page, 'preview');
  await upload();
  await expect(spinner).toBeVisible();
  await expect(frame).toBeHidden();
  await page.evaluate(async () => {
    const state = window as HeldPageWrite;
    await state.releasePageWrite!();
    delete state.releasePageWrite;
  });
  await expect(frame).toBeVisible();
  await expect(spinner).toBeHidden();
  await expect(y).toBeEnabled();
  const previous = await image.boundingBox();
  const replace = await holdPageArtwork(page, 'first.png', true);
  await interceptBookPageRequest(page, 'preview');
  await replace();
  await page.waitForFunction(() => (window as HeldPageWrite).releasePageWrite !== undefined);
  await expect(frame).toBeHidden();
  await expect(y).toBeDisabled();
  await expect(image).toBeVisible();
  expect(await image.boundingBox()).toEqual(previous);
  await page.evaluate(() => (window as HeldPageWrite).releasePageWrite!());
  await expect(frame).toBeVisible();
  await expect(y).toBeEnabled();
  await expect.poll(() => image.boundingBox()).not.toEqual(previous);
});

test('a late page upload respects a newer selection, clear and reopened editor', async ({ page }) => {
  const id = (testId: string) => page.getByTestId(testId);
  const open = async () => {
    await id('ribbon-book-pages').click();
    await id('book-pages-tab-artwork').click();
  };
  const select = id('page-design-artwork-select');
  const choose = async (name: RegExp) => {
    await select.click();
    await page.getByRole('option', { name }).click();
    await expect(select).toHaveText(name);
  };

  await openStudio(page);
  await importEpubFromWelcome(page, 'pages.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await id('ribbon-tab-design').click();
  await open();
  for (const action of ['select', 'clear', 'reopen', 'overwrite']) {
    const replace = action === 'overwrite';
    const release = await holdPageArtwork(page, replace ? 'pending-select.png' : 'pending-' + action + '.png', replace);
    if (action === 'reopen') {
      await id('book-pages-close').click();
      await open();
    }
    const choice = action === 'clear' ? /None/ : /plate/i;
    if (replace) await choose(/None/);
    await choose(choice);
    await release();
    await expect(select).toHaveText(choice);
  }
  await id('book-pages-close').click();
  await open();
  await expect(select).toHaveText(/plate/i);

  const finish = await holdPageArtwork(page, 'spread.png');
  await id('book-pages-stage').getByText('Spread', { exact: true }).click();
  await finish();
  await expect(select).toHaveText(/spread/i);
  await expect(id('page-design-artwork-dpi')).toHaveText('87 DPI');
  await expect(id('book-pages-spread-view')).toBeVisible();
});

test('delayed artwork cannot restore a removed page or roll back another insert', async ({ page }) => {
  const id = (testId: string) => page.getByTestId(testId);
  const add = async (kind: string) => {
    await id('book-pages-add-btn').click();
    await id('book-pages-add-kind-' + kind).click();
    await id('book-pages-add-confirm').click();
    await expect(id('page-design-added-text')).toBeVisible();
  };
  await openStudio(page);
  await importEpubFromWelcome(page, 'pages.epub', buildSampleEpub(), 'The Bindery Chronicles');
  await id('ribbon-tab-design').click();
  await id('ribbon-book-pages').click();
  await add('epigraph');
  await id('book-pages-tab-artwork').click();
  const afterEdit = await holdPageArtwork(page, 'inscription.png');
  await id('book-pages-tab-text').click();
  await id('page-design-added-text').fill('Words on the first leaf');
  await id('page-design-added-source').fill('The printers');
  await id('book-pages-tab-artwork').click();
  await afterEdit();
  await expect(id('page-design-artwork-select')).toHaveText(/None/);
  await id('book-pages-tab-text').click();
  await expect(id('page-design-added-text')).toHaveValue('Words on the first leaf');
  await expect(id('page-design-added-source')).toHaveValue('The printers');
  await id('book-pages-tab-artwork').click();
  const afterInsert = await holdPageArtwork(page, 'first-leaf.png');
  await add('dedication');
  const inscription = 'For my fellow readers';
  await id('page-design-added-text').fill(inscription);
  await id('book-pages-tab-artwork').click();
  await afterInsert();
  await id('book-pages-tab-text').click();
  await expect(id('page-design-added-text')).toHaveValue(inscription);

  await id('book-pages-rail-list').getByText('Epigraph', { exact: true }).click();
  await id('book-pages-tab-artwork').click();
  const afterRemoval = await holdPageArtwork(page, 'removed-leaf.png');
  await id('book-pages-tab-placement').click();
  await id('page-design-remove-added').click();
  await id('book-pages-confirm-remove-btn').click();
  await expect(id('book-pages-active-title')).toHaveText('Title Page');
  await id('book-pages-tab-artwork').click();
  await afterRemoval();
  await id('book-pages-close').click();
  const [archive] = await Promise.all([page.waitForEvent('download'), (await chooseExport(page, 'quire')).click()]);
  const entries = extractZipEntries(await readDownloadBuffer(archive));
  const manifest = JSON.parse(entries.find((e) => e.name === 'project.json')!.data.toString());
  expect(manifest.volumes[0].layout.added_pages).toMatchObject([{ kind: 'dedication', text: inscription }]);
});

async function dragArtworkDown(page: Page, frame: Locator) {
  const b = (await frame.boundingBox())!;
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2 + 8);
  await page.mouse.up();
}

test('a drag belongs to the artwork in view even if a peer replaces it before commit', async ({
  page, context,
}, info) => {
  test.skip(info.project.name !== 'local-native', 'Local Native synchronizes shared artwork before each command');
  const setup = async (tab: Page, title: string, width: number, height: number) => {
    await openStudio(tab);
    await importEpubFromWelcome(tab, title + '.epub', buildSampleEpub({ title }), title);
    await openTab(tab, 'design');
    await tab.getByTestId('ribbon-book-pages').click();
    await tab.getByTestId('page-design-file-input').setInputFiles({
      name: 'shared-plate.png', mimeType: 'image/png', buffer: buildSamplePng(width, height),
    });
    if (tab !== page) await tab.getByTestId('confirm-page-design-overwrite').click();
    await expect(tab.getByTestId('book-pages-artwork-frame')).toBeVisible();
  };
  await setup(page, 'First', 640, 320);
  const frame = page.getByTestId('book-pages-artwork-frame');
  await interceptBookPageRequest(page, 'frame');
  await dragArtworkDown(page, frame);
  await page.waitForFunction(() => Boolean((window as HeldPageWrite).releasePageWrite));

  const peer = await context.newPage();
  await setup(peer, 'Second', 320, 640);
  await page.evaluate(() => (window as HeldPageWrite).releasePageWrite!());
  const y = page.getByTestId('page-design-offset-y-input');
  await expect(y).toBeDisabled();
  await expect(y).toHaveValue('0');
  await frame.press('Shift+ArrowRight');
  await page.getByTestId('book-pages-close').click();
  const [archive] = await Promise.all([page.waitForEvent('download'), (await chooseExport(page, 'quire')).click()]);
  const files = extractZipEntries(await readDownloadBuffer(archive));
  const manifest = JSON.parse(files.find((f) => f.name === 'project.json')!.data.toString());
  expect(manifest.volumes[0].layout.title_page_framing).toMatchObject({ offset_y: 0, offset_x: 0.2 });
  await peer.close();
});

test('replacing artwork two pages share says which framing resets, and Undo brings it back', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  const framings = async () => {
    await id('book-pages-close').click();
    const [archive] = await Promise.all([page.waitForEvent('download'), (await chooseExport(page, 'quire')).click()]);
    const files = extractZipEntries(await readDownloadBuffer(archive));
    const { title_page_framing, end_page_framing } =
      JSON.parse(files.find((f) => f.name === 'project.json')!.data.toString()).volumes[0].layout;
    return { title: title_page_framing?.zoom ?? 1, end: end_page_framing?.zoom ?? 1 };
  };
  const openPages = async (card: 'title' | 'end') => {
    await id('ribbon-tab-design').click();
    await id('ribbon-book-pages').click();
    await id(`book-pages-card-${card}`).click();
    await id('book-pages-tab-artwork').click();
  };
  const plate = { name: 'shared.png', mimeType: 'image/png', buffer: buildSamplePng(640, 320) };
  const scale = id('page-design-scale-input');
  const prompt = id('page-design-overwrite-confirm');

  await openStudio(page);
  await importEpubFromWelcome(page, 'shared.epub', buildSampleEpub({ title: 'Shared plate' }), 'Shared plate');
  await openPages('title');
  await id('page-design-file-input').setInputFiles(plate);
  await expect(scale).toHaveValue('100');
  // The picker stays off until the library lists the upload; only then can it ask about a second.
  await expect(id('page-design-file-input')).toBeEnabled();
  // Neither a saved framing nor another page is affected yet, so the prompt names neither.
  await id('page-design-file-input').setInputFiles(plate);
  await expect(prompt.locator('p')).toHaveCount(1);
  await prompt.getByRole('button', { name: 'Cancel' }).click();
  await expect(prompt).toBeHidden();
  await scale.fill('150');
  await scale.press('Enter');
  await id('book-pages-card-end').click();
  await id('page-design-artwork-select').click();
  await page.getByRole('option', { name: /shared/ }).click();
  await scale.fill('130');
  await scale.press('Enter');
  expect(await framings()).toEqual({ title: 1.5, end: 1.3 });

  await openPages('title');
  await id('page-design-file-input').setInputFiles(plate);
  await expect(prompt).toContainText('This page\'s framing resets, even for the same image.');
  await expect(prompt).toContainText('Other pages with this image keep their framing.');
  await id('confirm-page-design-overwrite').click();
  await expect(scale).toHaveValue('100');
  expect(await framings()).toEqual({ title: 1, end: 1.3 });
  await id('btn-undo').click();
  expect(await (async () => { await openPages('title'); return framings(); })()).toEqual({ title: 1.5, end: 1.3 });
});

test('page artwork uses the printed SVG ratio for fields, frame and drag at every preview scale', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page);
  await importEpubFromWelcome(page, 'plates.epub', buildSampleEpub(), 'The Bindery Chronicles');
  // The artwork below is drawn to an A5 page, so the book types one: a new book's Fit page is
  // half an A4 sheet, 148.5 mm wide, and a 148 mm drawing would no longer fill it.
  await openPagePaper(page);
  await id('select-trim-preset-dialog').click();
  await page.getByRole('option', { name: /^A5/ }).click();
  await expect(id('select-trim-preset-dialog')).toContainText(/^A5/);
  await id('page-paper-close').click();
  await id('ribbon-tab-design').click();
  await id('ribbon-book-pages').click();
  await id('book-pages-tab-artwork').click();
  const paper = id('book-pages-stage-paper');
  const frame = id('book-pages-artwork-frame');
  const x = id('page-design-offset-x-input');
  const y = id('page-design-offset-y-input');
  const upload = async (name: string, size: string) => {
    const [chooser] = await Promise.all([
      page.waitForEvent('filechooser'),
      id('page-design-upload-btn').click(),
    ]);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" ${size}><path d="M0 0h80v70H0z"/></svg>`;
    await chooser.setFiles({ name: name + '.svg', mimeType: 'image/svg+xml', buffer: Buffer.from(svg) });
    await expect(id('page-design-artwork-select')).toContainText(name);
    await expect(paper.locator('img')).toBeVisible();
  };

  const include = id('page-design-include-switch');
  await upload('fullbleed', 'viewBox="0 0 148 210"');
  for (const included of [true, false]) {
    if (!included) await include.click();
    await expect(include).toHaveAttribute('aria-checked', String(included));
    for (const viewport of [{ width: 1366, height: 768 }, { width: 390, height: 844 }]) {
      await page.setViewportSize(viewport);
      await expect(x).toBeDisabled();
      await expect(y).toBeDisabled();
      await frame.press('Shift+ArrowDown');
      await expect(y).toHaveValue('0');
      const edge = (await paper.boundingBox())!;
      await expect.poll(() => paper.locator('img').boundingBox()).toEqual(edge);
    }
  }

  await upload('proportional', 'width="14.8" height="21"');
  await expect(x).toBeDisabled();
  await expect(y).toBeDisabled();

  await upload('fractional', 'width="148.4" height="210"');
  await expect(x).toBeDisabled();
  await expect(y).toBeEnabled();
  await frame.press('Shift+ArrowDown');
  await expect(y).toHaveValue('20');
  await include.click();
  await expect(include).toHaveAttribute('aria-checked', 'true');
  await expect(y).toHaveValue('20');
  await dragArtworkDown(page, frame);
  await expect(y).toHaveValue('100');
  await expect(x).toHaveValue('0');
});

test('a narrow plate crop moves in opposite directions on the source and the printed page', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 390, height: 844 });
  await importEpubFromWelcome(page, 'crop.epub', buildSampleEpub({
    illustration: buildSamplePng(739, 1050),
  }), 'The Bindery Chronicles');
  await id('ribbon-tab-manuscript').click();
  const savedOffset = async () => {
    await id('images-close').click();
    const [download] = await Promise.all([page.waitForEvent('download'), (await chooseExport(page, 'quire')).click()]);
    const files = extractZipEntries(await readDownloadBuffer(download));
    const project = JSON.parse(files.find((f) => f.name === 'project.json')!.data.toString());
    return project.image_overrides['OEBPS/plate.png'];
  };
  await id('ribbon-open-images').click();
  await id('image-caption-input').fill('');
  await id('image-placement-control').getByRole('radio', { name: 'Plate' }).click();
  await id('image-plate-fit-control').getByRole('radio', { name: 'Fill page' }).click();
  await id('image-tab-image').click();
  await dragArtworkDown(page, id('image-crop-frame'));
  expect(await savedOffset()).toMatchObject({ offset_x: 0, offset_y: 1 });

  await id('ribbon-tab-manuscript').click();
  await id('ribbon-open-images').click();
  await id('image-tab-page').click();
  await dragArtworkDown(page, id('image-page-preview').locator('[data-link="crop"]'));
  expect(await savedOffset()).toMatchObject({ offset_x: 0, offset_y: -1 });
});

test('zooming an illustration scrolls it under its tools and never changes the printed crop', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 1366, height: 768 });
  await importEpubFromWelcome(page, 'zoom.epub', buildSampleEpub({
    illustration: buildSamplePng(900, 700),
  }), 'The Bindery Chronicles');
  await id('ribbon-tab-manuscript').click();
  await id('ribbon-open-images').click();
  await dismissVisibleNotices(page);
  const viewport = id('image-viewport');
  const pill = id('image-preview-zoom-pill');
  const readout = pill.getByTestId('zoom-readout');
  const crop = id('image-crop-px');
  // Each tool around the figure must receive a press at its centre, whatever the artwork does.
  const coveredTools = () => id('image-stage-surface').evaluate((figure) => {
    const stage = figure.closest('[data-q-slot="options-stage"]')!;
    return Array.from(stage.querySelectorAll<HTMLElement>('button')).filter((tool) => {
      const r = tool.getBoundingClientRect();
      if (!r.width) return false;
      const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
      return !tool.contains(hit);
    }).map((tool) => tool.getAttribute('aria-label') ?? tool.innerText);
  });

  const scrolls = () => viewport.evaluate((el) => ({
    x: el.scrollWidth > el.clientWidth, y: el.scrollHeight > el.clientHeight,
  }));

  for (const view of ['image', 'page'] as const) {
    await id(`image-tab-${view}`).click();
    const art = id(view === 'image' ? 'image-crop-frame' : 'image-page-preview');
    await expect(readout).toHaveText('100%');
    await expect(viewport).not.toHaveAttribute('data-can-pan');
    const printed = view === 'image' ? await crop.innerText() : null;

    // Ctrl + wheel keeps the point under the pointer on a side that scrolls, as on the Spread and
    // Sheets canvases. A side with room to spare has nothing to scroll, so its middle stays put.
    const fitted = (await art.boundingBox())!;
    const x = Math.round(fitted.x + fitted.width * 0.4);
    const y = Math.round(fitted.y + fitted.height * 0.45);
    await page.mouse.move(x, y);
    await page.keyboard.down('Control');
    let zoomed = fitted;
    for (let i = 0; i < 4; i++) {
      const [before, was] = [await readout.innerText(), zoomed];
      await page.mouse.wheel(0, -120);
      await expect(readout).not.toHaveText(before);
      zoomed = (await art.boundingBox())!;
      const scrolling = await scrolls();
      for (const [side, size, pointer] of [['x', 'width', x], ['y', 'height', y]] as const) {
        const held = scrolling[side] ? (pointer - was[side]) / was[size] : 0.5;
        const moved = zoomed[side] + held * zoomed[size] - (was[side] + held * was[size]);
        expect(Math.abs(moved), `${view}, step ${i + 1}, ${side}`).toBeLessThanOrEqual(1);
      }
    }
    await page.keyboard.up('Control');
    expect(await scrolls()).toEqual({ x: true, y: true });
    await expect(viewport).toHaveAttribute('data-can-pan', '');
    expect(await coveredTools()).toEqual([]);

    // A drag on paper, or on a crop with nowhere to go, moves the viewport and nothing else.
    const free = view === 'image' ? { x, y } : await art.evaluate((paper) => {
      const clip = paper.closest('[data-testid="image-viewport"]')!.getBoundingClientRect();
      const p = paper.getBoundingClientRect();
      for (let y = clip.top + 40; y < clip.bottom - 70; y += 6) {
        for (let x = Math.max(clip.left, p.left) + 60; x < Math.min(clip.right, p.right) - 60; x += 6) {
          const hit = document.elementFromPoint(x, y);
          if (hit && paper.contains(hit) && !hit.closest('[data-link="crop"]')) return { x, y };
        }
      }
      throw new Error('no bare paper in view');
    });
    await page.mouse.move(free.x, free.y);
    await page.mouse.down();
    await page.mouse.move(free.x + 24, free.y + 18, { steps: 4 });
    await expect(viewport).toHaveAttribute('data-panning', '');
    await page.mouse.up();
    const panned = (await art.boundingBox())!;
    expect(panned.x - zoomed.x).toBeCloseTo(24, 0);
    expect(panned.y - zoomed.y).toBeCloseTo(18, 0);
    if (printed !== null) await expect(crop).toHaveText(printed);

    // The buttons zoom about the middle and stop at the largest step.
    while (await pill.getByTestId('btn-zoom-in').isEnabled()) await pill.getByTestId('btn-zoom-in').click();
    expect(await coveredTools()).toEqual([]);
    await pill.getByTestId('btn-zoom-width').click();
    expect(await viewport.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    await pill.getByTestId('btn-zoom-fit').click();
    await expect(viewport).not.toHaveAttribute('data-can-pan');
    const refitted = (await art.boundingBox())!;
    for (const side of ['x', 'y', 'width', 'height'] as const) {
      expect(refitted[side]).toBeCloseTo(fitted[side], 0);
    }
  }

  // Every side handle can scroll clear of the page thumbnail, and the thumbnail of the scrollbar.
  await id('image-tab-image').click();
  const inset = id('image-page-inset');
  const east = id('image-crop-handle-e');
  while (await pill.getByTestId('btn-zoom-in').isEnabled()) {
    await pill.getByTestId('btn-zoom-in').click();
    await viewport.evaluate((el) => { el.scrollLeft = el.scrollWidth; });
    const [handle, thumb, clip] = [await east.boundingBox(), await inset.boundingBox(), await viewport.boundingBox()];
    expect(handle!.x + handle!.width).toBeLessThanOrEqual(thumb!.x);
    expect(thumb!.x + thumb!.width).toBeLessThanOrEqual(clip!.x + clip!.width - 7);
  }

  // Turning the picture while zoomed keeps its middle in the middle.
  const offCentre = () => viewport.evaluate((el) => [
    el.scrollLeft - (el.scrollWidth - el.clientWidth) / 2, el.scrollTop - (el.scrollHeight - el.clientHeight) / 2,
  ]);
  const turned = async () => {
    const box = (await id('image-crop-frame').boundingBox())!;
    return box.width < box.height;
  };
  await pill.getByTestId('btn-zoom-fit').click();
  for (let i = 0; i < 4; i++) await pill.getByTestId('btn-zoom-in').click();
  await page.getByRole('button', { name: 'Rotate 90° right' }).click();
  await expect.poll(turned).toBe(true);
  for (const off of await offCentre()) expect(Math.abs(off)).toBeLessThanOrEqual(2);
  await page.getByRole('button', { name: 'Rotate 90° left' }).click();
  await expect.poll(turned).toBe(false);
  for (const off of await offCentre()) expect(Math.abs(off)).toBeLessThanOrEqual(2);
  await pill.getByTestId('btn-zoom-fit').click();

  // The same zoomed picture: dragging a corner crops, dragging the crop moves it, neither scrolls.
  await pill.getByTestId('btn-zoom-in').click();
  await pill.getByTestId('btn-zoom-in').click();
  const scroll = () => viewport.evaluate((el) => [el.scrollLeft, el.scrollTop]);
  await viewport.evaluate((el) => { el.scrollTo(el.scrollWidth, el.scrollHeight); });
  const atCorner = await scroll();
  const corner = (await id('image-crop-handle-se').boundingBox())!;
  const full = await crop.innerText();
  await page.mouse.move(corner.x + corner.width / 2, corner.y + corner.height / 2);
  await page.mouse.down();
  await page.mouse.move(corner.x - 80, corner.y - 60, { steps: 5 });
  await page.mouse.up();
  await expect(crop).not.toHaveText(full);
  expect(await scroll()).toEqual(atCorner);
  const size = await crop.innerText();
  const frame = (await id('image-crop-frame').boundingBox())!;
  const inside = (await viewport.boundingBox())!;
  const grab = { x: inside.x + inside.width / 2, y: inside.y + inside.height / 2 };
  await page.mouse.move(grab.x, grab.y);
  await page.mouse.down();
  await page.mouse.move(grab.x + 20, grab.y + 15, { steps: 4 });
  await page.mouse.up();
  const moved = (await id('image-crop-frame').boundingBox())!;
  expect(moved.x - frame.x).toBeGreaterThan(10);
  expect(moved.y - frame.y).toBeGreaterThan(5);
  await expect(crop).toHaveText(size);
  expect(await scroll()).toEqual(atCorner);
});

test.describe('Illustrations on a short touch screen', () => {
  test.use({ hasTouch: true });

  test('a fitted picture keeps its corner grips clear of the tools on every phone', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 320, height: 568 });
    await importEpubFromWelcome(page, 'plate.epub', buildSampleEpub({
      illustration: buildSamplePng(900, 700), chapters: 1, paragraphsPerChapter: 2,
    }));
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await id('image-tab-image').click();
    for (const [width, height] of [[320, 568], [360, 640], [375, 667], [390, 844]]) {
      await page.setViewportSize({ width, height });
      for (const corner of ['nw', 'ne', 'sw', 'se']) {
        const grip = id(`image-crop-handle-${corner}`);
        await expect(grip, `${width}x${height}`).toBeVisible();
        await expect.poll(() => grip.evaluate((el) => {
          const b = el.getBoundingClientRect();
          return [[1, 1], [b.width - 1, 1], [1, b.height - 1], [b.width - 1, b.height - 1]].every(([x, y]) =>
            el.contains(document.elementFromPoint(b.x + x, b.y + y)));
        }), `${corner} at ${width}x${height}`).toBe(true);
      }
    }
  });

  test('two fingers move the zoomed view where one finger moves the crop', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'plate.epub', buildSampleEpub({
      illustration: buildSamplePng(900, 700), chapters: 1, paragraphsPerChapter: 2,
    }));
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await id('image-tab-image').click();
    const frame = id('image-crop-frame');
    const viewport = id('image-viewport');
    await frame.press('-');
    await frame.press('-');
    const zoomIn = id('image-preview-zoom-pill').getByTestId('btn-zoom-in');
    for (let i = 0; i < 5; i++) await zoomIn.click();
    await expect(viewport).toHaveAttribute('data-can-pan', '');

    const scroll = () => viewport.evaluate((el) => ({ x: el.scrollLeft, y: el.scrollTop }));
    // Where the crop sits on the picture, whatever part of it is in view.
    const crop = () => frame.evaluate((el) => [el.style.left, el.style.top, el.style.width, el.style.height]);
    const cdp = await page.context().newCDPSession(page);
    type Finger = { x: number; y: number; id: number };
    const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', touchPoints: Finger[]) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints });
    const port = (await viewport.boundingBox())!;
    const one = { x: port.x + port.width / 2 - 20, y: port.y + port.height / 2, id: 1 };
    const two = { ...one, x: one.x + 45, id: 2 };
    const by = (finger: Finger, dx: number, dy: number) => ({ ...finger, x: finger.x + dx, y: finger.y + dy });
    const [scrolled, cropped] = [await scroll(), await crop()];

    // The first finger has begun to move the crop when the second lands. That move is undone.
    await touch('touchStart', [one]);
    await touch('touchMove', [by(one, 12, 0)]);
    await expect.poll(crop).not.toEqual(cropped);
    await touch('touchStart', [by(one, 12, 0), two]);
    await expect.poll(crop).toEqual(cropped);
    await touch('touchMove', [by(one, 42, -20), by(two, 30, -20)]);
    await expect.poll(scroll).toEqual({ x: scrolled.x - 30, y: scrolled.y + 20 });
    // Either finger alone does nothing more until both have lifted.
    await touch('touchEnd', [by(two, 30, -20)]);
    await touch('touchMove', [by(two, 60, -40)]);
    await touch('touchEnd', []);
    expect(await scroll()).toEqual({ x: scrolled.x - 30, y: scrolled.y + 20 });
    expect(await crop()).toEqual(cropped);

    await touch('touchStart', [one]);
    await touch('touchMove', [by(one, 12, 0)]);
    await touch('touchEnd', []);
    await expect.poll(crop).not.toEqual(cropped);
    expect(await scroll()).toEqual({ x: scrolled.x - 30, y: scrolled.y + 20 });
  });

  test('both grips and the pan target stay reachable at either end of a narrow crop', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 320, height: 700 });
    await importEpubFromWelcome(page, 'strip.epub', buildSampleEpub({
      illustration: buildSamplePng(640, 151), chapters: 1, paragraphsPerChapter: 2,
    }));
    await expect(id('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await id('image-tab-image').click();

    const crop = id('image-crop-frame');
    const pixels = id('image-crop-px');
    const grip = (edge: string) => id(`image-crop-handle-${edge}`);
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: width === 320 ? 700 : 844 });
      for (const vertical of [false, true]) {
        if (vertical) await id('image-rotate-cw').click();
        await expect(id('image-rotation-value')).toHaveText(vertical ? '90°' : '0°');
        const edges = vertical ? ['n', 's'] : ['w', 'e'];
        for (const [index, edge] of edges.entries()) {
          await expect(grip(edge)).toBeVisible();
          const initial = await pixels.innerText();
          const frame = (await crop.boundingBox())!;
          const box = (await grip(edge).boundingBox())!;
          const x = box.x + box.width / 2;
          const y = box.y + box.height / 2;
          const distance = (index === 0 ? 1 : -1) * 0.6;
          await page.mouse.move(x, y);
          await page.mouse.down();
          await page.mouse.move(x + (vertical ? 0 : distance * frame.width),
            y + (vertical ? distance * frame.height : 0), { steps: 6 });
          await page.mouse.up();
          await expect(pixels).not.toHaveText(initial);
          // A target can have its full CSS width while a sibling steals part of the hit area.
          for (const side of edges) {
            await expect.poll(() => grip(side).evaluate((el, vertical) => {
              const b = el.getBoundingClientRect();
              const span = vertical ? b.height : b.width;
              for (let i = 0.5; i < span; i++) {
                const hit = document.elementFromPoint(b.x + (vertical ? b.width / 2 : i),
                  b.y + (vertical ? i : b.height / 2));
                if (!el.contains(hit)) return false;
              }
              return true;
            }, vertical)).toBe(true);
          }
          expect(await crop.evaluate((el) => {
            const b = el.getBoundingClientRect();
            return document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2) === el;
          })).toBe(true);
          await id('image-crop-reset').click();
          await expect(pixels).toHaveText(initial);
        }
        if (vertical) await id('image-rotate-ccw').click();
      }
    }
    await id('images-close').click();
  });

  test('the collapsed toolbar and wrapped footer leave the last field reachable', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 568, height: 320 });
    await importEpubFromWelcome(page, 'short.epub', buildSampleEpub({ paragraphsPerChapter: 2 }));
    await expect(id('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    const last = id('image-cap-natural-switch');
    await expect(last).toBeVisible();
    await expect(id('toast-ok')).toHaveCount(0);
    await last.click();
    await expect(last).not.toBeChecked();
    await expect(last).toBeInViewport({ ratio: 1 });
    await id('images-close').click();
    await expect(id('images-dialog')).toBeHidden();
  });
});

test('illustration drafts guard browser reload until their edits reach the shelf', async ({ page }, testInfo) => {
  test.skip(testInfo.project.name !== 'browser-wasm', 'Browser shelf autosave');
  const id = (name: string) => page.getByTestId(name);
  const guarded = () => page.evaluate(() => {
    const event = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  });
  const openImages = async () => {
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await expect(id('image-caption-input')).toBeVisible();
  };
  await openStudio(page);
  const title = 'Illustration drafts';
  await importEpubFromWelcome(page, 'drafts.epub', buildSampleEpub({ title }), title);
  await openImages();
  await expect.poll(guarded).toBe(false);

  const caption = id('image-caption-input');
  await caption.fill('A revised caption');
  expect(await guarded()).toBe(true);
  await caption.press('Enter');
  await expect(id('image-caption-reset')).toBeEnabled();
  await expect.poll(guarded).toBe(false);

  const width = id('image-slider-width').locator('input');
  await page.clock.install();
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  await width.press('ArrowLeft');
  const stepped = await width.inputValue();
  expect(await guarded()).toBe(true);
  await page.clock.resume();
  await expect.poll(guarded).toBe(false);

  await page.reload();
  await page.locator('[data-testid^="welcome-shelf-open-"]').filter({ hasText: title }).click();
  await openImages();
  await expect(caption).toHaveValue('A revised caption');
  await expect(width).toHaveValue(stepped);
});

test.describe('Image framing, rotation, alignment, and full-page artwork fit', () => {
  test('a vector reports the height-limited width through caption edits without a raster DPI', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await importEpubFromWelcome(page, 'vector.epub', buildSampleEpub({
      imageFilename: 'strip.svg', chapters: 1, paragraphsPerChapter: 2,
      illustration: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 50 600"><rect width="50" height="600"/></svg>'),
    }));
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await expect(id('image-dpi-badge')).toHaveText('Vector');
    await expect(id('image-cap-natural-switch')).toHaveCount(0);
    await expect(id('image-width-note')).toContainText('page height');
    const width = id('image-width-readout');
    const captioned = await width.innerText();
    const limit = captioned.split('→')[1].trim();
    await expect(id('image-width-note')).toHaveAttribute('data-q-tip', `Page height limit (${limit})`);
    const paper = id('image-page-preview');
    const guide = id('image-requested-width');
    const box = (await guide.boundingBox())!;
    const art = (await paper.locator('img').boundingBox())!;
    const pageBox = (await paper.boundingBox())!;
    expect(box.width).toBeGreaterThan(art.width);
    expect(box.height).toBeCloseTo(art.height, 1);
    expect(box.y + box.height).toBeLessThanOrEqual(pageBox.y + pageBox.height);
    await page.mouse.click(box.x + 2, box.y + box.height / 2);
    await expect(id('image-slider-width').locator('input')).toBeFocused();
    await id('image-caption-input').fill('');
    await expect(width).not.toHaveText(captioned);
    const without = await width.innerText();
    expect(Number.parseFloat(without.split('→')[1])).toBeGreaterThan(Number.parseFloat(captioned.split('→')[1]));
    await expect(id('image-slider-width').locator('input')).toHaveAttribute('aria-valuetext', without);
    await id('images-close').click();
    await id('ribbon-open-images').click();
    await expect(width).toHaveText(without);
    await id('image-caption-reset').click();
    await expect(width).toHaveText(captioned);
  });

  test('each quarter turn keeps the complete hairline inside its frame and discloses the scale', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'line.epub', buildSampleEpub({
      illustration: buildSamplePng(1, 4000), chapters: 1, paragraphsPerChapter: 2,
    }));
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    for (const degrees of [0, 90, 180, 270]) {
      const vertical = degrees % 180 === 0;
      const readout = id('image-width-readout');
      if (vertical) await expect(readout).toContainText('<0.1%');
      else await expect(readout).not.toContainText('<0.1%');
      for (const surface of ['image-page-preview', 'image-page-inset']) {
        if (surface === 'image-page-inset') await id('image-tab-image').click();
        const image = id(surface).locator('img');
        await expect(id('image-preview-fidelity')).toBeVisible();
        await expect(image).toBeVisible();
        const { ink, frame } = await image.evaluate((el) => ({
          ink: el.getBoundingClientRect().toJSON(),
          frame: el.parentElement!.getBoundingClientRect().toJSON(),
        }));
        expect(vertical ? ink.width : ink.height).toBe(1);
        // A half-pixel drift can remove all the ink when the frame clips the rotated source.
        for (const edge of ['left', 'right', 'top', 'bottom']) {
          expect(ink[edge]).toBeCloseTo(frame[edge], 1);
        }
      }
      await id('image-rotate-cw').click();
      await expect(id('image-rotation-value')).toHaveText(`${(degrees + 90) % 360}°`);
      await id('image-tab-page').click();
    }
  });

  test('plate drafts and saved frames agree across caption wraps, leading and trim sizes', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const studio = await openStudio(page);
    await importEpubFromWelcome(page, 'caption.epub', buildSampleEpub({ chapters: 1, paragraphsPerChapter: 2 }));
    const height = () => id('image-page-preview').locator('img').evaluate(
      (image) => image.parentElement!.getBoundingClientRect().height,
    );
    // Exercise the first character past a wrap on two differently sized text blocks. Both widths are
    // typed: a new book's Fit page follows the paper, and the line lengths are measured for these.
    for (const [width, leading, lineLength, fit] of [[148, 11, 70, 'margins'], [112, 18, 48, 'cover']] as const) {
      await openPagePaper(page);
      await id('select-trim-preset-dialog').click();
      if (width === 148) {
        // 148 x 210 is A5, which the select names, with no custom field.
        await page.getByRole('option', { name: /^A5/ }).click();
        await expect(id('select-trim-preset-dialog')).toContainText(/^A5/);
      } else {
        await page.getByRole('option', { name: 'Custom (mm)' }).click();
        await id('input-trim-width-dialog').fill(String(width));
        await id('input-trim-width-dialog').press('Enter');
        await expect(id('input-trim-width-dialog')).toHaveValue(String(width));
      }
      await id('page-paper-close').click();
      await id('ribbon-tab-design').click();
      await id('input-leading').fill(String(leading));
      await id('input-leading').press('Enter');
      await expect(id('input-leading')).toHaveValue(String(leading));
      await expect(studio).toHaveAttribute('data-quire-busy', '');
      await id('ribbon-tab-manuscript').click();
      await id('ribbon-open-images').click();
      await id('image-placement-control').getByRole('radio', { name: 'Plate' }).click();
      if (fit === 'cover') await id('image-plate-fit-control').getByRole('radio', { name: 'Fill page' }).click();
      await expect(id('image-page-preview')).toHaveAttribute('data-plate-fit', fit);
      await expect(studio).toHaveAttribute('data-quire-busy', '');
      let previous = Infinity;
      for (const length of [lineLength, lineLength + 1]) {
        const caption = ('a'.repeat(lineLength) + ' ').repeat(5) + 'é'.repeat(length);
        await id('image-caption-input').fill(caption);
        const draft = await height();
        expect(draft).toBeLessThan(previous);
        previous = draft;
        await id('images-close').click();
        await id('ribbon-open-images').click();
        await expect(id('image-caption-input')).toHaveValue(caption);
        await expect.poll(height).toBeCloseTo(draft, 1);
      }
      await id('images-close').click();
    }
  });

  test('one Undo restores mixed DPI limits and the phone picker edits the same images', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const files = extractZipEntries(buildSampleEpub({
      illustration: buildSamplePng(500, 700), chapters: 2, paragraphsPerChapter: 2,
    }));
    const chapter = files.find((f) => f.name.endsWith('/chap1.xhtml'))!;
    const manifest = files.find((f) => f.name.endsWith('.opf'))!;
    for (const [name, width] of [['raven', 440], ['valley', 800]] as const) {
      files.push({ name: `OEBPS/${name}.png`, data: buildSamplePng(width, 540) });
      manifest.data = Buffer.from(manifest.data.toString().replace('</manifest>',
        `<item id="${name}" href="${name}.png" media-type="image/png"/></manifest>`));
      chapter.data = Buffer.from(chapter.data.toString().replace('</body>',
        `<figure><img src="${name}.png" alt="${name}"/></figure></body>`));
    }
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'gallery.epub', buildZip(files), 'The Bindery Chronicles');
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    const limits = id('image-dpi-limits');
    const single = id('image-cap-natural-switch');
    await expect(limits).toContainText('3/3');
    await single.click();
    await expect(limits).toContainText('2/3');
    await id('image-toggle-original').click();
    await id('image-dpi-all-on').focus();
    await page.keyboard.press('ArrowRight');
    await expect(limits).toContainText('0/3');
    await expect(id('image-dpi-all-off')).toBeEnabled();
    await expect(id('image-dpi-all-off')).toBeFocused();
    await expect(id('image-toggle-original')).toHaveAttribute('aria-pressed', 'true');
    await id('images-close').click();
    await id('btn-undo').click();
    await id('ribbon-open-images').click();
    await expect(limits).toContainText('2/3');
    await expect(single).not.toBeChecked();

    await page.setViewportSize({ width: 390, height: 844 });
    await id('images-phone-picker-trigger').click();
    await expect(limits).toContainText('2/3');
    await id('image-dpi-all-on').click();
    await expect(limits).toContainText('3/3');
    await page.keyboard.press('Escape');
    await expect(id('images-picker-sheet')).toBeHidden();
    await expect(single).toBeChecked();

    await page.setViewportSize({ width: 1366, height: 768 });
    await id('images-close').click();
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-split-books').click();
    await id('split-here-2').click();
    await id('confirm-split-books').click();
    await id('left-tab-physical').click();
    await id('volume-card-2').click();
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await expect(id('images-empty')).toContainText('No illustrations in this book');
    await expect(limits).toContainText('All books');
    await id('image-dpi-all-off').click();
    await expect(limits).toContainText('0/3');
    await expect(id('image-dpi-all-off')).toBeEnabled();
    await id('image-dpi-all-off').focus();
    await page.keyboard.press('ArrowLeft');
    await expect(limits).toContainText('3/3');
    await expect(id('image-dpi-all-on')).toBeEnabled();
    await expect(id('image-dpi-all-on')).toBeFocused();
    await page.keyboard.press('ArrowRight');
    await expect(limits).toContainText('0/3');
    await id('images-close').click();
    await id('volume-card-1').click();
    await id('ribbon-open-images').click();
    await expect(single).not.toBeChecked();
  });

  test('phone image navigation exposes the selected preview or text and preserves normal dialog exits', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const phone = { width: 390, height: 844 };
    await openStudio(page, phone);
    await importEpubFromWelcome(page, 'phone.epub', buildSampleEpub({
      illustration: buildSamplePng(64, 32),
    }), 'The Bindery Chronicles');
    const inspect = async () => {
      await id('status-inspector-toggle').click();
      if (await id('inspector-tab-images').getAttribute('aria-expanded') !== 'true') {
        await id('inspector-tab-images').click();
      }
    };
    await inspect();
    await id('inspector-image-page').click();
    await expect(id('craft-inspector')).toBeHidden();
    await expect(id('preview-toolbar')).toBeVisible();

    await page.setViewportSize({ width: 1366, height: 768 });
    await inspect();
    const open = id('inspector-section-images').getByRole('button', { name: /Illustrations/ });
    await open.click();
    await expect(id('images-dialog')).toBeVisible();
    await page.setViewportSize(phone);
    await id('images-phone-picker-trigger').click();
    await expect(id('images-picker-sheet')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(id('images-picker-sheet')).toBeHidden();
    await id('images-close').click();
    await expect(id('craft-inspector')).toBeVisible();

    for (const target of ['spread', 'text']) {
      await open.click();
      await id(`image-show-in-${target}`).click();
      await expect(id('images-dialog')).toBeHidden();
      await expect(id('craft-inspector')).toBeHidden();
      if (target === 'spread') {
        await expect(id('preview-toolbar')).toBeVisible();
        await inspect();
      } else {
        await expect(id('block-card-1-1')).toBeInViewport();
        await expect(id('block-card-1-1')).toHaveClass(/Focused/);
      }
    }
  });

  test('a shared image reports print measurements only for placements in the open book', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const book = extractZipEntries(buildSampleEpub({ chapters: 3, illustration: buildSamplePng(400, 1100) }));
    for (const name of ['chap2.xhtml', 'chap3.xhtml']) {
      const chapter = book.find((e) => e.name.endsWith(name))!;
      chapter.data = Buffer.from(chapter.data.toString().replace(
        '</body>', '<figure><img src="plate.png" alt="Another view"/></figure></body>',
      ));
    }
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'shared.epub', buildZip(book), 'The Bindery Chronicles');
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-split-books').click();
    await id('split-here-2').click();
    await id('split-toggle-3').click();
    await id('confirm-split-books').click();
    await id('ribbon-open-images').click();
    const badge = id('image-dpi-badge');
    await expect(badge).toHaveText(/\d+ DPI/);
    const measured = await badge.innerText();
    for (const [index, label, reason] of [
      [1, 'Book 2', 'Open Book 2'],
      [2, 'Excluded', 'excluded from print'],
    ] as const) {
      const field = id(`image-caption-input-${index}`);
      await expect(field).toHaveAccessibleName(new RegExp(label));
      await field.focus();
      await expect(badge).toHaveText(label);
      await expect(id('image-rail-card-OEBPS/plate.png')).toContainText(label);
      await expect(id('image-dpi-hint')).toContainText(reason);
      await expect(id('image-width-note')).toHaveCount(0);
      await expect(id('image-cap-natural-switch')).toBeEnabled();
      await id('image-caption-input').focus();
      await expect(badge).toHaveText(measured);
    }
    await id('image-caption-input-1').fill('Revised in Book 2');
    await id('image-show-in-spread').click();
    await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().volumeId)).toBe(2);
    // Spread brought Design forward; Illustrations is on the Manuscript tab.
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await expect(id('image-caption-input-1')).toHaveValue('Revised in Book 2');
    await expect(badge).toHaveText(/\d+ DPI/);
    await id('image-caption-input').focus();
    await expect(badge).toHaveText('Book 1');

    await id('image-caption-reset-1').click();
    await expect(id('images-next-low-dpi')).toBeVisible();
    await id('image-caption-input').focus();
    await expect(badge).toHaveText('Book 1');
    await id('images-next-low-dpi').click();
    await expect(badge).toHaveText(/\d+ DPI/);
    await expect(id('image-preview-caption')).toHaveCount(0);
  });

  for (const width of [390, 1366]) {
    test(`image findings keep their chapter and row on a shared page at ${width}px`, async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      const files = extractZipEntries(buildSampleEpub({ chapters: 2, paragraphsPerChapter: 0 }));
      const manifest = files.find((f) => f.name.endsWith('.opf'))!;
      const second = files.find((f) => f.name.endsWith('/chap2.xhtml'))!;
      for (const name of ['raven', 'wren']) {
        files.push({ name: `OEBPS/${name}.png`, data: buildSamplePng(64, 32) });
        manifest.data = Buffer.from(manifest.data.toString().replace('</manifest>',
          `<item id="${name}" href="${name}.png" media-type="image/png"/></manifest>`));
        const figure = `<figure><img src="${name}.png" alt="${name}"/></figure>`;
        second.data = Buffer.from(second.data.toString().replace('</body>', figure.repeat(2) + '</body>'));
      }
      const studio = await openStudio(page, { width, height: 844 });
      await importEpubFromWelcome(page, 'shared.epub', buildZip(files), 'The Bindery Chronicles');
      await id('ribbon-tab-design').click();
      await id('btn-more-typeset-options').click();
      await openOptionsSection(page, 'opener');
      await id('select-chapter-start').click();
      await page.getByRole('option', { name: /Same page/i }).click();
      await page.keyboard.press('Escape');
      await expect(id('typeset-craft-dialog')).toBeHidden();
      await expect(studio).toHaveAttribute('data-quire-busy', '');
      if (!await id('ribbon-compile-book').isVisible()) await id('ribbon-tab-design').click();
      await id('ribbon-compile-book').click();
      await expect(id('spread-toolbar')).toBeVisible();
      await id('status-warnings').click();
      if (await id('inspector-tab-images').getAttribute('aria-expanded') !== 'true') {
        await id('inspector-tab-images').click();
      }
      const links = id('inspector-image-page');
      await expect(links).toHaveCount(3);
      const target = await links.last().getAttribute('data-inspector-page');
      await expect(links.first()).toHaveAttribute('data-inspector-page', target!);
      await expect(links.last()).toContainText('Folio 2');
      await links.last().click();
      await expect(id(`spread-page-${target}`)).toBeVisible();
      if (width === 390) {
        await expect(id('phone-return-pos')).toHaveText('3 of 3');
        await id('phone-return-prev').click();
        await id('phone-return-back').click();
        await expect(links.nth(1)).toBeFocused();
        await links.first().click();
        await id('phone-return-next').click();
      } else {
        await expect(id('tree-node-2')).toHaveAttribute('aria-selected', 'true');
      }
      await id('view-mode-edit').click();
      await expect(id(width === 390 ? 'block-card-2-0' : 'block-card-2-2')).toHaveClass(/Focused/);
    });
  }

  test('a repeated illustration follows the focused figure in quick preview, print and text', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const book = extractZipEntries(buildSampleEpub({ illustration: buildSamplePng(400, 1100) }));
    const opener = book.find((e) => e.name.endsWith('/chap1.xhtml'))!;
    opener.data = Buffer.from(opener.data.toString().replace(
      '</body>',
      '<blockquote><figure><img src="plate.png" alt="Another view"/></figure></blockquote></body>',
    ));
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'repeated.epub', buildZip(book), 'The Bindery Chronicles');
    const openImages = async () => {
      await id('ribbon-tab-manuscript').click();
      await id('ribbon-open-images').click();
      await expect(id('image-caption-occurrences')).toBeVisible();
    };
    await openImages();
    await id('image-caption-input-1').focus();
    await id('image-show-in-spread').click();
    await expect.poll(() => id('preview-toolbar').evaluate((toolbar) =>
      Math.max(Number(toolbar.dataset.quireSpreadLeftPage), Number(toolbar.dataset.quireSpreadRightPage)),
    )).toBeGreaterThan(1);

    await id('ribbon-tab-design').click();
    await id('ribbon-compile-book').click();
    await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().compileState)).toBe('ready');
    await id('status-warnings').click();
    if (await id('inspector-tab-images').getAttribute('aria-expanded') !== 'true') {
      await id('inspector-tab-images').click();
    }
    const link = id('inspector-image-page');
    await expect(link).toContainText(/p\. \d+/);
    const printed = Number(await link.getAttribute('data-inspector-page'));
    await link.click();
    await expect(id(`spread-page-${printed}`)).toBeVisible();
    await id('inspector-section-images').getByRole('button', { name: /Illustrations/ }).click();
    const captions = id('image-caption-occurrences');
    await expect(captions).toContainText(`p. ${printed}`);
    const first = Number((await captions.innerText()).match(/p\. (\d+)/)?.[1]);
    expect(first).toBeLessThan(printed);
    const worst = await id('image-dpi-badge').innerText();
    await id('image-caption-input').focus();
    await expect(id('image-dpi-badge')).not.toHaveText(worst);
    await id('images-next-low-dpi').click();
    await expect(id('image-dpi-badge')).toHaveText(worst);
    await id('image-caption-input').focus();
    await id('image-show-in-spread').click();
    await expect(id(`spread-page-${first}`)).toBeVisible();
    await openImages();
    await id('image-caption-input-1').focus();
    const path = await captions.locator('[data-occurrence-key]').nth(1).getAttribute('data-occurrence-key');
    const [node, block] = path!.split(/[.:]/);
    await id('image-show-in-text').click();
    await expect(id(`block-card-${node}-${block}`)).toBeInViewport();
    await expect(id(`block-card-${node}-${block}`)).toHaveClass(/Focused/);
  });

  test('Customize Book Pages frames wide artwork with Fit/Fill/Margins, rotation, scale, and live DPI', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await closeTutorialGuide(page);

    // Open Book Options > Custom Pages.
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('book-options-customize-pages').click();
    const dialog = page.getByTestId('page-design-dialog');
    await expect(dialog).toBeVisible();

    // Text commits live: switching pages in the rail keeps the edit, with no guard in the way.
    const titleInput = page.getByTestId('page-design-title-input');
    const originalTitle = await titleInput.inputValue();
    await titleInput.fill('Committed Title Draft');
    await page.getByTestId('book-pages-card-end').click();
    await expect(page.getByTestId('book-pages-active-title')).toHaveText('End-of-Book Page');
    await expect(dialog.getByTestId('dialog-dirty-guard')).toHaveCount(0);
    await page.getByTestId('book-pages-card-title').click();
    await expect(titleInput).toHaveValue('Committed Title Draft');
    await titleInput.fill(originalTitle);
    await titleInput.press('Enter');
    await expect(titleInput).toHaveValue(originalTitle);

    // Upload a 2:1 wide landscape PNG (800x400) onto the tutorial's Title Page: a Fit page, half an
    // A4 sheet (148.5x210 mm).
    const widePng = buildSamplePng(800, 400);
    await page.getByTestId('page-design-file-input').setInputFiles({
      name: `wide-cover-${Date.now()}.png`,
      mimeType: 'image/png',
      buffer: widePng,
    });
    await expect(page.getByTestId('book-pages-artwork-frame')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('page-design-fit-control')).toBeVisible();
    const uploadTelemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    expect(uploadTelemetry.lastToast).toMatch(/Registered/);

    // Default Fit page (contain): 800px across 148.5mm -> 136.8, floored to 136 DPI.
    const dpiBadge = page.getByTestId('page-design-artwork-dpi');
    await expect(dpiBadge).toHaveText('136 DPI', { timeout: 15_000 });
    // The wide artwork spans the page's width, so there is no room to pan across.
    const offsetX = page.getByTestId('page-design-offset-x-input');
    await expect(offsetX).toBeDisabled();

    // Switch to Fill page (cover): 400px stretches across 210mm -> ~48 DPI, and X pan unlocks.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Fill page' }).click();
    await expect(dpiBadge).toHaveText('48 DPI', { timeout: 15_000 });
    await expect(offsetX).toBeEnabled();
    await expect(page.getByTestId('page-design-reset-framing')).toBeEnabled();

    // Rotate 90° clockwise: 400x800 portrait across 148.5mm -> ~68 DPI.
    await page.getByTestId('page-design-rotate-cw').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('90°');
    await expect(dpiBadge).toHaveText('68 DPI', { timeout: 15_000 });

    // Switch to Margins: 400x800 portrait is height-bound by body_h (~176mm) -> ~115 DPI.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Margins' }).click();
    await expect(dpiBadge).toHaveText('115 DPI', { timeout: 15_000 });

    // Audit layout while framing controls are open.
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);

    // Reset framing returns to 0° and Contain (136 DPI).
    await page.getByTestId('page-design-reset-framing').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('0°');
    await expect(dpiBadge).toHaveText('136 DPI', { timeout: 15_000 });
    await expect(page.getByTestId('page-design-reset-framing')).toBeDisabled();

    // Apply Fill page + 90°, close dialog, and compile cleanly.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Fill page' }).click();
    await page.getByTestId('page-design-rotate-cw').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('90°');
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toBeHidden();

    // Close Book Options if it re-opened, then compile.
    const bookOpt = page.getByTestId('typeset-craft-dialog');
    if (await bookOpt.isVisible()) {
      await bookOpt.getByRole('button', { name: 'Close Book Options' }).click();
      await expect(bookOpt).toBeHidden();
    }
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
  });

  test('A refused caption stays editable on every route away from the Page controls', async ({ page }) => {
    // A long translated error must fit without moving the settings out of view.
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 1024, height: 768 });
    await importEpubFromWelcome(page, 'captions.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    const caption = page.getByTestId('image-caption-input');
    const refused = 'x'.repeat(501);
    await caption.fill(refused);
    for (const leave of [
      () => page.getByTestId('image-tab-image').click(),
      () => page.getByTestId('image-page-preview').locator('[data-link="crop"]').click(),
      () => page.getByTestId('image-placement-control').getByRole('radio', { name: 'Masquée' }).click(),
      () => page.keyboard.press('Escape'),
      () => page.getByTestId('images-close').click(),
    ]) {
      await leave();
      await expect(page.getByTestId('image-caption-error')).toBeVisible();
      await expect(caption).toBeFocused();
      await expect(caption).toHaveValue(refused);
    }
    const settings = page.getByTestId('images-dialog').locator('[data-q-slot="options-scroll"]');
    expect(await settings.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);

    await caption.fill('Revised caption');
    await page.getByTestId('image-tab-image').click();
    await expect(page.getByTestId('image-tab-image')).toHaveAttribute('aria-selected', 'true');
    await page.getByTestId('images-close').click();
    await expect(page.getByTestId('images-dialog')).toBeHidden();
    await page.getByTestId('ribbon-open-images').click();
    await expect(caption).toHaveValue('Revised caption');
  });

  test('Illustrations Studio rotates, aligns, crops by dragging, switches Plate fit, resets, and compiles', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await closeTutorialGuide(page);

    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    const dialog = page.getByTestId('images-dialog');
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('image-alignment-control')).toBeVisible();
    await expect(page.getByTestId('image-reset-defaults')).toBeDisabled();

    // Each section shows its own stage view; Width and Resolution belong to the Page section.
    const stage = page.getByTestId('image-preview-stage');
    await expect(stage).toHaveAttribute('data-view', 'page');
    await expect(page.getByTestId('image-slider-width')).toBeVisible();
    await expect(page.getByTestId('image-cap-natural-switch')).toBeVisible();

    // The resolution notice floats on the stage, so its arrival and departure never move the
    // settings: the tutorial plates print at 150 DPI until Width % drops below the 200 DPI mark.
    const notice = page.getByTestId('image-preview-stage').getByTestId('image-dpi-hint');
    await expect(notice).toBeVisible();
    const captionTop = async () => (await page.getByTestId('image-caption-input').boundingBox())!.y;
    const topWithNotice = await captionTop();
    const widthRange = page.getByTestId('image-slider-width').locator('input[type="range"]');
    await widthRange.focus();
    await widthRange.press('Home');
    await expect(notice).toHaveCount(0);
    expect(await captionTop()).toBe(topWithNotice);
    await widthRange.press('End');
    await expect(notice).toBeVisible();
    expect(await captionTop()).toBe(topWithNotice);

    // A notice raised while the dialog is open sits in the free stretch of its footer row, clear of
    // the footer's buttons, so nothing in the body is covered; nothing in the dialog moves while it
    // shows or after it leaves.
    await dismissVisibleNotices(page);
    const footer = dialog.locator('[data-q-dialog-footer]');
    const stageBox = await stage.boundingBox();
    const footerBox = (await footer.boundingBox())!;
    expect(stageBox).not.toBeNull();
    await raiseImageTooLargeNotice(page);
    const toastStack = page.getByTestId('toast-stack');
    await expect(toastStack.locator('> *')).toHaveCount(1);
    await expect(toastStack).toHaveAttribute('data-q-toast-lane', '');
    // Measured once its entrance (a short slide up) has finished.
    await toastStack.locator('> *').evaluate((el) => Promise.all(el.getAnimations().map((a) => a.finished)));
    const noticeBox = (await toastStack.locator('> *').boundingBox())!;
    expect(noticeBox.y).toBeGreaterThanOrEqual(footerBox.y);
    expect(noticeBox.y + noticeBox.height).toBeLessThanOrEqual(footerBox.y + footerBox.height);
    expect(noticeBox.x).toBeGreaterThanOrEqual(footerBox.x);
    expect(noticeBox.x + noticeBox.width).toBeLessThanOrEqual(footerBox.x + footerBox.width);
    for (const button of await footer.getByRole('button').all()) {
      const b = (await button.boundingBox())!;
      const apart = b.x >= noticeBox.x + noticeBox.width || b.x + b.width <= noticeBox.x;
      expect(apart, `the notice clears ${await button.textContent()}`).toBe(true);
    }
    const covered = (await page.evaluate(() => window.__quireAgent.auditLayout())).occludedControls.filter((c) =>
      (c.coveredBy as unknown as { testId?: string } | null)?.testId?.startsWith('toast-'),
    );
    expect(covered).toEqual([]);
    expect(await stage.boundingBox()).toEqual(stageBox);
    expect(await footer.boundingBox()).toEqual(footerBox);
    await dismissVisibleNotices(page);
    expect(await stage.boundingBox()).toEqual(stageBox);
    expect(await footer.boundingBox()).toEqual(footerBox);

    // The notice follows what the footer row holds: content that appears in the row (here a wide
    // button the test adds beside the low-resolution link) moves the notice clear of it, though
    // the dialog itself does not move, and it moves back when that content goes.
    await raiseImageTooLargeNotice(page);
    await expect(toastStack).toHaveAttribute('data-q-toast-lane', '');
    const laneLeft = () =>
      toastStack.evaluate((el) => Number.parseFloat(el.style.getPropertyValue('--q-toast-left')));
    const leftBefore = await laneLeft();
    const addedRight = await footer.evaluate((row) => {
      const added = document.createElement('button');
      added.type = 'button';
      added.textContent = 'Added to the row';
      added.dataset.testid = 'footer-added';
      added.style.width = '320px';
      added.style.flex = 'none';
      row.querySelector('[data-testid="images-next-low-dpi"]')!.after(added);
      return added.getBoundingClientRect().right;
    });
    await expect.poll(laneLeft).toBeGreaterThanOrEqual(addedRight);
    await footer.evaluate((row) => row.querySelector('[data-testid="footer-added"]')?.remove());
    await expect.poll(laneLeft).toBe(leftBefore);
    await dismissVisibleNotices(page);

    // Rotate 90 degrees clockwise on the Image section, then align Left on the Page section.
    await page.getByTestId('image-tab-image').click();
    await expect(stage).toHaveAttribute('data-view', 'image');
    await expect(page.getByTestId('image-slider-width')).toHaveCount(0);
    await expect(page.getByTestId('image-grayscale-switch')).toBeVisible();
    const rotation = page.getByTestId('image-rotation-value');
    await expect(rotation).toHaveText('0°');
    const cropPx = page.getByTestId('image-crop-px');
    await expect(cropPx).not.toBeEmpty();
    const fullCrop = await cropPx.textContent();
    await page.getByTestId('image-rotate-cw').click();
    await expect(rotation).toHaveText('90°');
    await page.getByTestId('image-tab-page').click();
    await expect(stage).toHaveAttribute('data-view', 'page');
    await page.getByTestId('image-alignment-control').getByRole('radio', { name: 'Left' }).click();
    await expect(page.getByTestId('image-reset-defaults')).toBeEnabled();

    // Crop by dragging the south-east handle inward: the crop shrinks and Crop reset unlocks.
    await page.getByTestId('image-tab-image').click();
    const rotatedFullCrop = await cropPx.textContent();
    const handle = (await page.getByTestId('image-crop-handle-se').boundingBox())!;
    await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2);
    await page.mouse.down();
    await page.mouse.move(handle.x - 40, handle.y - 40, { steps: 6 });
    await page.mouse.up();
    await expect(cropPx).not.toHaveText(rotatedFullCrop!);
    await expect(page.getByTestId('image-crop-reset')).toBeEnabled();
    const croppedFrame = (await page.getByTestId('image-crop-frame').boundingBox())!;

    // Escape mid-drag cancels the pan, restores the frame, and never opens the lightbox on mouseup.
    await page.mouse.move(
      croppedFrame.x + croppedFrame.width / 2,
      croppedFrame.y + croppedFrame.height / 2,
    );
    await page.mouse.down();
    await page.mouse.move(croppedFrame.x + 10, croppedFrame.y + 10, { steps: 4 });
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('image-inspect-lightbox')).toHaveCount(0);
    await expect
      .poll(async () => {
        const box = (await page.getByTestId('image-crop-frame').boundingBox())!;
        return [Math.round(box.x), Math.round(box.y)];
      })
      .toEqual([Math.round(croppedFrame.x), Math.round(croppedFrame.y)]);

    // Switch to Plate: the Plate fit control replaces alignment.
    await page.getByTestId('image-tab-page').click();
    await page.getByTestId('image-placement-control').getByRole('radio', { name: 'Plate' }).click();
    await expect(page.getByTestId('image-plate-fit-control')).toBeVisible();
    await expect(page.getByTestId('image-alignment-control')).toHaveCount(0);
    await page.getByTestId('image-plate-fit-control').getByRole('radio', { name: 'Fill page' }).click();

    await dismissVisibleNotices(page);
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);

    // Compact viewport (760x700): scrolling the controls keeps the live preview in view.
    await page.setViewportSize({ width: 760, height: 700 });
    await page.getByTestId('image-tab-image').click();
    await page.getByTestId('image-grayscale-switch').scrollIntoViewIfNeeded();
    const previewBox = await page.getByTestId('image-preview-stage').boundingBox();
    expect(previewBox && previewBox.y >= 0 && previewBox.height > 40).toBe(true);
    await page.setViewportSize({ width: 1366, height: 768 });

    // Hidden placement marks the preview Hidden and disables rotation.
    await page.getByTestId('image-tab-page').click();
    await page.getByTestId('image-placement-control').getByRole('radio', { name: 'Hidden' }).click();
    await expect(page.getByTestId('image-hidden-pill')).toBeVisible();
    await page.getByTestId('image-tab-image').click();
    await expect(page.getByTestId('image-rotate-cw')).toBeDisabled();

    // Reset restores the defaults: 0 degrees, Inline with alignment, full crop.
    await page.getByTestId('image-reset-defaults').click();
    await expect(rotation).toHaveText('0°');
    await expect(cropPx).toHaveText(fullCrop!);
    await expect(page.getByTestId('image-reset-defaults')).toBeDisabled();
    await page.getByTestId('image-tab-page').click();
    await expect(page.getByTestId('image-alignment-control')).toBeVisible();

    // Rotate once more, close, and compile cleanly.
    await page.getByTestId('image-tab-image').click();
    await page.getByTestId('image-rotate-ccw').click();
    await expect(rotation).toHaveText('270°');
    await page.getByTestId('images-close').click();
    await expect(dialog).toBeHidden();

    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
  });

  function illustratedFiles(names: string[]) {
    const files = extractZipEntries(buildSampleEpub({ chapters: 1, paragraphsPerChapter: 1 }));
    const chapter = files.find((entry) => entry.name.endsWith('/chap1.xhtml'))!;
    const manifest = files.find((entry) => entry.name.endsWith('.opf'))!;
    for (const [i, name] of names.entries()) {
      files.push({ name: `OEBPS/${name}.png`, data: buildSamplePng(100 + i, 90) });
      manifest.data = Buffer.from(manifest.data.toString().replace('</manifest>',
        `<item id="figure-${i}" href="${name}.png" media-type="image/png"/></manifest>`));
      chapter.data = Buffer.from(chapter.data.toString().replace('</body>',
        `<figure><img src="${name}.png" alt="${name}"/></figure></body>`));
    }
    return files;
  }

  test('single illustrations round-trip under the same names and bytes as Download all', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const names = ['atlas/plate', 'PLATE', 'sea-wall', 'sea+wall', 'île.3', 'leaves'.repeat(14), 'reed'];
    const files = illustratedFiles(names);
    const download = async (button: string) => {
      const [file] = await Promise.all([page.waitForEvent('download'), id(button).click()]);
      return { name: file.suggestedFilename(), data: await readDownloadBuffer(file) };
    };
    const zip = async () => extractZipEntries((await download('images-download-all')).data);
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'plates.epub', buildZip(files), 'The Bindery Chronicles');
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    const original = await zip();
    const picked = [];
    for (const stem of names) {
      const path = `OEBPS/${stem}.png`;
      const row = id(`image-rail-card-${path}`);
      await row.click();
      await expect(row).toHaveAttribute('aria-selected', 'true');
      const single = await download('image-download-one');
      expect(single.data).toEqual(files.find((file) => file.name === path)!.data);
      expect(original).toContainEqual(single);
      picked.push({ name: single.name, mimeType: 'image/png', buffer: single.data });
    }
    const input = id('images-replace-all-input');
    const apply = id('replace-all-apply');
    await input.setInputFiles(picked);
    await expect(id('replace-all-summary')).toContainText(`Unchanged: ${picked.length}`);
    await expect(apply).toBeDisabled();
    await id('replace-all-cancel').click();

    const edited = { ...picked[0], buffer: buildSamplePng(319, 143) };
    await input.setInputFiles([edited, ...picked.slice(1)]);
    await expect(id('replace-all-summary')).toContainText('Replace: 1');
    await expect(apply).toBeDisabled();
    await expect(id('replace-all-select-matches')).not.toBeChecked();
    await id('replace-all-select-matches').press('Space');
    await apply.click();
    await expect(id('images-replace-all-dialog')).toBeHidden();
    expect(await zip()).toEqual(original.map((item) =>
      item.name === edited.name ? { ...item, data: edited.buffer } : item));
  });

  test('matching images keep one selection across windowed rows, phone review and Undo', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const editions = ['North', 'South'].map((side) => `PineForest-Gatefold-${side}-Chapter-Proof-2026-v3`);
    const matches = [...editions, ...Array.from({ length: 34 }, (_, i) => `art-${String(i).padStart(2, '0')}`)];
    const files = illustratedFiles([...matches, 'broken']);
    const replacements = matches.map((name, i) => ({ name: `${name}.png`, data: buildSamplePng(200 + i, 150) }));
    const loose = (entry: { name: string; data: Buffer }) => ({
      name: entry.name, mimeType: 'image/png', buffer: entry.data,
    });
    const bundle = {
      name: 'plates.zip', mimeType: 'application/zip',
      buffer: buildZip([
        ...replacements.slice(1),
        { name: 'plate.png', data: files.find((entry) => entry.name.endsWith('/plate.png'))!.data },
        { name: 'broken.png', data: Buffer.from('damaged') },
        { name: 'absent.png', data: buildSamplePng(160, 120) },
      ]),
    };
    const pick = async () => {
      if (await id('images-phone-picker-trigger').isVisible()) await id('images-phone-picker-trigger').click();
      const [chooser] = await Promise.all([page.waitForEvent('filechooser'), id('images-replace-all').click()]);
      await chooser.setFiles([loose(replacements[0]), bundle]);
      await expect(dialog).toBeVisible();
    };
    const dialog = id('images-replace-all-dialog');
    const apply = id('replace-all-apply');
    const all = id('replace-all-select-matches');
    const row = (name: string) => dialog.getByRole('checkbox', { name: `${name}.png`, exact: true });
    const count = (n: number) => expect(apply).toHaveText(`Replace ${n} image${n === 1 ? '' : 's'}`);
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'plates.epub', buildZip(files), 'The Bindery Chronicles');
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await pick();
    await count(matches.length);
    await expect(id('replace-all-source-zip')).toHaveText(bundle.name);
    await expect(all).toBeChecked();
    await all.press('Space');
    await count(0);
    await expect(apply).toBeDisabled();
    await row(matches[0]).click();
    await expect(all).toHaveAttribute('aria-checked', 'mixed');
    await count(1);
    await row(matches[3]).click({ modifiers: ['Shift'] });
    await count(4);
    await all.press('Space');
    await count(matches.length);
    await row(matches[0]).press('Space');
    await expect(all).toHaveAttribute('aria-checked', 'mixed');
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(row(matches[0])).not.toBeChecked();
    const labels = dialog.locator('[role="gridcell"]:nth-child(3) [data-q-slot="filename"][data-q-tip]');
    const visible = new Set<string>();
    for (const name of editions) {
      const label = labels.filter({ hasText: name });
      await expect(label).toHaveAttribute('data-q-tip', name + '.png');
      const shown = await label.locator('[data-display]').getAttribute('data-display');
      expect(shown).toMatch(/….*\.png$/);
      visible.add(shown!);
    }
    expect(visible.size).toBe(editions.length);
    await expect(row(matches.at(-1)!)).toHaveCount(0);
    await id('replace-all-rows').hover();
    await page.mouse.wheel(0, 5_000);
    await expect(row(matches.at(-1)!)).toBeChecked();
    for (const name of ['plate', 'broken', 'absent']) {
      await expect(row(name)).toBeDisabled();
      await expect(row(name)).not.toBeChecked();
    }
    await row(matches.at(-1)!).click();
    await count(matches.length - 2);
    await apply.click();
    await expect(dialog).toBeHidden();
    await pick();
    await count(2);
    await expect(row(matches[0])).toBeChecked();
    await expect(row(matches.at(-1)!)).toBeChecked();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(id('images-dialog')).toBeVisible();
    await page.setViewportSize({ width: 1366, height: 768 });
    await id('images-close').click();
    await id('btn-undo').click();
    await id('ribbon-open-images').click();
    await pick();
    await count(matches.length);
    await id('replace-all-cancel').click();
    await expect(dialog).toBeHidden();
    await id('images-close').click();
  });

  test('Replace all names a source archive only when the binder picked a ZIP', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await startTutorialFromWelcome(page);
    await closeTutorialGuide(page);
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();

    const plate = (name: string, side: number) => ({
      name,
      mimeType: 'image/png',
      buffer: buildSamplePng(side, side),
    });
    const plates = {
      name: 'plates.zip',
      mimeType: 'application/zip',
      buffer: buildZip([{ name: 'plate-a.png', data: buildSamplePng(300, 300) }]),
    };
    const loose = Array.from({ length: 257 }, (_, i) => ({
      name: `spare-${i}.png`, mimeType: 'image/png', buffer: Buffer.from([i]),
    }));
    const extra = { ...plates, name: 'extra.zip' };
    const picks = [
      { pick: 'loose files only', files: [plate('plate.png', 300), plate('other.png', 200)], archive: null },
      { pick: 'a ZIP', files: [plates], archive: 'plates.zip' },
      { pick: 'a ZIP with a loose file', files: [plates, plate('other.png', 200)], archive: 'plates.zip' },
      { pick: 'more loose files than upload slots followed by a ZIP', files: [...loose, plates], archive: plates.name },
      { pick: 'a second ZIP stays a separate row', files: [plates, ...loose, extra], archive: plates.name },
    ];
    const batchDialog = page.getByTestId('images-replace-all-dialog');
    const sourceZip = batchDialog.getByTestId('replace-all-source-zip');
    for (const { pick, files, archive } of picks) {
      await page.getByTestId('images-replace-all-input').setInputFiles(files);
      await expect(batchDialog, pick).toBeVisible({ timeout: 15_000 });
      await expect(batchDialog, pick).toContainText(`(${files.length} file${files.length === 1 ? '' : 's'})`);
      if (files.includes(extra)) {
        await expect(batchDialog.getByTestId('replace-all-summary')).toContainText('Unreadable: 1');
      }
      if (archive === null) {
        await expect(sourceZip, pick).toBeHidden();
        await expect(sourceZip, pick).toHaveText(/^\s*$/);
      } else {
        await expect(sourceZip, pick).toBeVisible();
        await expect(sourceZip, pick).toHaveText(archive);
      }
      await page.getByTestId('replace-all-cancel').click();
      await expect(batchDialog, pick).toBeHidden();
    }
  });

  test('Illustrations keeps both view choices and the fitted artwork clear of its tools', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 1024, height: 768 });
    await importEpubFromWelcome(page, 'artwork.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    await dismissVisibleNotices(page);
    const stage = page.getByTestId('image-stage-surface');
    const views = page.getByTestId('image-stage-view-switch');
    for (const [width, height] of [[719, 650], [641, 700], [390, 844], [320, 640]]) {
      await page.setViewportSize({ width, height });
      await expect.poll(() => views.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
      for (const view of ['page', 'image']) {
        await views.getByRole('radio').nth(view === 'image' ? 0 : 1).click();
        const target = view === 'page' ? 'image-page-preview' : 'image-crop-frame';
        await expect(stage.getByTestId(target)).toBeVisible();
        await expect.poll(() => stage.evaluate((el, id) => {
          const rect = (name: string) => el.querySelector(`[data-testid="${name}"]`)!.getBoundingClientRect();
          const bounds = el.getBoundingClientRect();
          const art = rect(id);
          const tools = rect('image-preview-zoom-pill');
          const clear = art.right <= tools.left || art.left >= tools.right || art.bottom <= tools.top;
          return clear && art.top >= bounds.top && art.bottom <= bounds.bottom;
        }, target), `${view} at ${width}px`).toBe(true);
      }
    }
  });

  test('both width endpoints keep the whole thumb reachable and its focus ring visible', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'fr'));
    await openStudio(page, { width: 320, height: 700 });
    // A height-limited plate shows both widths alongside a resolution warning.
    await importEpubFromWelcome(page, 'tall.epub', buildSampleEpub({
      chapters: 1, paragraphsPerChapter: 2, illustration: buildSamplePng(147, 990),
    }));
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-open-images').click();
    await dismissVisibleNotices(page);
    const slider = id('image-slider-width').locator('input');
    const thumb = id('image-width-thumb');
    for (const width of [320, 1366]) {
      await page.setViewportSize({ width, height: 700 });
      for (const key of ['Home', 'End']) {
        await slider.press(key);
        await expect(slider).toBeFocused();
        const endpoint = await slider.inputValue();
        const edge = await thumb.evaluate((el, key) => {
          const r = el.getBoundingClientRect();
          const clip = el.closest('[data-q-slot="options-scroll"]')!.getBoundingClientRect();
          const style = getComputedStyle(el);
          return {
            x: key === 'Home' ? r.left + 1 : r.right - 1,
            y: r.top + r.height / 2,
            room: Math.min(r.left - clip.left, clip.right - r.right),
            ring: parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset),
          };
        }, key);
        expect(edge.ring).toBeGreaterThan(0);
        expect(edge.room).toBeGreaterThanOrEqual(edge.ring);
        await slider.click();
        await expect(slider).not.toHaveValue(endpoint);
        await page.mouse.click(edge.x, edge.y);
        await expect(slider).toHaveValue(endpoint);
      }
      if (width === 320) {
        const strip = id('images-phone-readout-strip');
        await expect(strip.getByTestId('image-dpi-hint')).toBeVisible();
        await expect.poll(() => strip.evaluate((el) => {
          const r = el.getBoundingClientRect();
          const label = el.firstElementChild!.getBoundingClientRect();
          const badge = el.lastElementChild!.getBoundingClientRect();
          return Math.abs((label.left - r.left) - (r.right - badge.right));
        })).toBeLessThanOrEqual(1);
      }
    }
  });

  test('on Phone the readout strip carries the resolution warning and the preview stays clear', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    await startTutorialFromWelcome(page);
    await closeTutorialGuide(page);
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    const dialog = page.getByTestId('images-dialog');
    await expect(dialog).toBeVisible();
    // The tutorial plates print at 150 DPI: the strip badge holds the warning, its advice the tip.
    const stripWarning = dialog.getByTestId('images-phone-readout-strip').getByTestId('image-dpi-hint');
    await expect(stripWarning).toBeVisible();
    await expect(stripWarning).toHaveAttribute('data-q-tip', /200\+ DPI recommended/);
    await expect(dialog.getByTestId('image-dpi-hint')).toHaveCount(1);
  });

  test('Illustrations rail keeps a very long unbroken image filename inside its column on desktop and phone', async ({
    page,
  }) => {
    const longImageFilename =
      'frontispieceplateunbrokenextremelylongfilenamewithoutanyseparatorsforsafefitting01.png';
    const epub = buildSampleEpub({
      title: 'Long Asset Name Study',
      chapters: 2,
      paragraphsPerChapter: 3,
      imageFilename: longImageFilename,
    });

    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'long-asset-name.epub', epub, 'Long Asset Name Study');

    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-open-images').click();
    const dialog = page.getByTestId('images-dialog');
    await expect(dialog).toBeVisible();
    await dismissVisibleNotices(page);

    // Desktop rail card fits its container without overflowing or pushing its DPI badge past the edge.
    const railCard = dialog.locator('[data-testid^="image-rail-card-"]').first();
    await expect(railCard).toBeVisible();
    await expect(railCard).toContainText('frontispieceplateunbroken');
    const desktopMetrics = await railCard.evaluate((card) => {
      const cardRect = card.getBoundingClientRect();
      const parentRect = card.parentElement!.getBoundingClientRect();
      const label = card.firstElementChild as HTMLElement | null;
      const labelStyle = label ? getComputedStyle(label) : null;
      const badge = card.querySelector('[data-q-slot="badge"]');
      const badgeRect = badge?.getBoundingClientRect() ?? null;
      return {
        cardOverflowX: card.scrollWidth - card.clientWidth,
        cardWithinParent: cardRect.right <= parentRect.right + 1,
        badgeWithinCard: badgeRect !== null && badgeRect.right <= cardRect.right + 1,
        labelTruncates:
          labelStyle?.overflowX === 'hidden' && labelStyle?.textOverflow === 'ellipsis',
      };
    });
    expect(desktopMetrics.cardOverflowX).toBeLessThanOrEqual(1);
    expect(desktopMetrics.cardWithinParent).toBe(true);
    expect(desktopMetrics.badgeWithinCard).toBe(true);
    expect(desktopMetrics.labelTruncates).toBe(true);

    const desktopAudit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(desktopAudit.clippedControls).toEqual([]);
    expect(desktopAudit.horizontalOverflows).toEqual([]);
    expect(desktopAudit.occludedControls).toEqual([]);
    expect(desktopAudit.contrastIssues).toEqual([]);
    expect(desktopAudit.runtimeErrors).toEqual([]);

    // Phone picker trigger and full-height picker sheet keep the same long filename contained.
    await page.setViewportSize({ width: 390, height: 844 });
    const trigger = dialog.getByTestId('images-phone-picker-trigger');
    await expect(trigger).toBeVisible();
    const triggerOverflow = await trigger.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(triggerOverflow).toBeLessThanOrEqual(1);

    await trigger.click();
    const pickerSheet = page.getByTestId('images-picker-sheet');
    await expect(pickerSheet).toBeVisible();
    const sheetCard = pickerSheet.locator('[data-testid^="image-rail-card-"]').first();
    await expect(sheetCard).toBeVisible();
    const sheetOverflow = await sheetCard.evaluate((el) => el.scrollWidth - el.clientWidth);
    expect(sheetOverflow).toBeLessThanOrEqual(1);

    const phoneAudit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(phoneAudit.clippedControls).toEqual([]);
    expect(phoneAudit.horizontalOverflows).toEqual([]);
    expect(phoneAudit.occludedControls).toEqual([]);
    expect(phoneAudit.contrastIssues).toEqual([]);
    expect(phoneAudit.runtimeErrors).toEqual([]);
  });
});
