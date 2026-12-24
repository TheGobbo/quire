import { describe, expect, it, vi } from 'vitest';
import { createShelfClient } from './testHarness';
import { holdReply, openPagedBook, pdfOf, type PrintedChapter, SIXTEEN_PAGES } from './testPagedBook';

type PagedBook = Awaited<ReturnType<typeof openPagedBook>>;

const openSixteenPages = async (chapters = SIXTEEN_PAGES) => {
  const book = await openPagedBook([chapters]);
  await book.state().compileActiveVolume();
  return book;
};

/** Selects a chapter in Manuscript with no scroll left over from how it got there. */
const settleOn = async ({ state }: PagedBook, nodeId: number) => {
  await state().selectNode(nodeId, true);
  expect(state().activeChapter?.node_id).toBe(nodeId);
  const scroll = state().pendingTextScrollBlock;
  if (scroll) state().clearPendingTextScroll(scroll.token);
};

/** Opening Manuscript reads no chapter: the sheets that would move it are out of date. */
const expectManuscriptStaysOn = async ({ client, state }: PagedBook, nodeId: number) => {
  vi.mocked(client.readChapter).mockClear();
  state().setRibbonTab('manuscript');
  await Promise.resolve();
  await Promise.resolve();
  expect(state().previewBusyLabel).toBeNull();
  expect(client.readChapter).not.toHaveBeenCalled();
  expect(state().activeChapter?.node_id).toBe(nodeId);
  expect(state().selectedNodeId).toBe(nodeId);
  expect(state().pendingTextScrollBlock).toBeNull();
};

describe('reading position across Manuscript, Design and Print', () => {
  const BOOK_1: PrintedChapter[] = [[1, 3, 8], [2, 9, 14]];
  const BOOK_2: PrintedChapter[] = [[86, 3, 8], [87, 9, 14], [88, 15, 20], [89, 21, 26]];

  /** Book 2 of two, on Chapter 89: 26 pages in signatures of four and three sheets. */
  const openSecondBook = async () => {
    const book = await openPagedBook([BOOK_1, BOOK_2]);
    await book.state().selectNode(89, true);
    expect(book.state()).toMatchObject({ activeVolumeId: 2, selectedNodeId: 89 });
    return book;
  };
  const editParagraph = async ({ state }: PagedBook, text: string, block = 12) => {
    state().setTextDraft(`89:${block}`, text);
    expect(await state().applyTextDraft(`89:${block}`)).toBe(true);
    expect(state()).toMatchObject({ diagnostics: null, imposedOutput: null });
  };

  it('opens an untouched book on its title page and its first sheet', async () => {
    const { state } = await openPagedBook([BOOK_1, BOOK_2]);
    await state().compileActiveVolume();
    expect(state().activeSpreadPage).toBe(1);
    await state().imposeActiveVolume();
    expect(state().activeSheetIndex).toBe(0);
  });

  it('goes to the page and the sheet of the paragraph edited last, with or without the PDF', async () => {
    const book = await openSecondBook();
    const { state } = book;
    await editParagraph(book, 'Revised');
    await state().compileActiveVolume();
    // Chapter 89 prints on pages 21 to 26, so block 12 of 20 is on page 21 + floor(12 * 6 / 20).
    expect(state().activeSpreadPage).toBe(24);

    await editParagraph(book, 'Revised again');
    await book.showSheets();
    expect(state()).toMatchObject({ canvasView: 'imposed', compiledPdfBytes: null, activeSpreadPage: 24 });
    expect(book.sideInView()).toBe('Sheet 7 front');
    state().setRibbonTab('design');
    expect(state()).toMatchObject({ canvasView: 'spread', compiledPdfBytes: null, activeSpreadPage: 24 });

    state().setRibbonTab('manuscript');
    book.setState({ activeSpreadPage: 1, compiledPdfBytes: null });
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(24);
  });

  it('finds the sheet of the edited paragraph when one page is left out and only fronts print', async () => {
    const book = await openSecondBook();
    await editParagraph(book, 'Revised', 14);
    await book.state().updateImposition({ duplex_mode: 'fronts_only', page_range: '!1' });
    await book.showSheets();
    // Page 25 prints as the 24th page, on Sheet 7. The 25th would be on Sheet 6.
    expect(book.state().activeSpreadPage).toBe(25);
    expect(book.sideInView()).toBe('Sheet 7 front');
  });

  it('follows a page turned in Design to its sheet, and a chapter picked in Print to its page', async () => {
    const book = await openSecondBook();
    const { state } = book;
    await book.showSheets();
    state().setRibbonTab('design');
    state().setActiveSpreadPage(5);
    state().setRibbonTab('print');
    expect(book.sideInView()).toBe('Sheet 3 front');
    await state().selectNode(87);
    expect(state().canvasView).toBe('imposed');
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(9);
  });

  it('keeps the signature picked in Print through Design, and when Low Memory renders it again', async () => {
    const book = await openSecondBook();
    const { state } = book;
    await book.showSheets();
    await state().jumpToSignature(2);
    const signature2 = state().activeSheetIndex;
    for (let pass = 0; pass < 2; pass += 1) {
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(17);
      state().setRibbonTab('print');
      expect(state().activeSheetIndex).toBe(signature2);
    }
    state().setRibbonTab('design');
    await state().setMemoryProfile('low_memory');
    book.releaseSheets();
    await book.showSheets();
    expect(state()).toMatchObject({ activeSpreadPage: 17, activeSheetIndex: signature2 });
  });

  it('carries a page turned inside a chapter through Print to the paragraph in Manuscript', async () => {
    const book = await openSecondBook();
    const { state } = book;
    await book.showSheets();
    state().setRibbonTab('design');
    await state().selectNode(86);
    expect(state().activeSpreadPage).toBe(3);
    state().setActiveSpreadPage(7);
    state().setRibbonTab('print');
    // Chapter 86 prints on pages 3 to 8, so page 7 starts at block ceil((7 - 3) * 20 / 6).
    await book.expectManuscriptOpens(86, 14);
  });

  it('starts a picked chapter on its first page whatever page Quick Preview was on', async () => {
    const book = await openSecondBook();
    const { client, state } = book;
    await book.showSheets();
    state().setRibbonTab('design');
    book.setState({ chapterPreview: await client.previewChapterSvg(2, 86), previewSpreadPage: 2 });
    await state().selectNode(86);
    expect(state().activeSpreadPage).toBe(3);
  });

  it('opens the first chapter printed on the side in view', async () => {
    const book = await openSecondBook();
    await book.showSheets();
    await book.state().jumpToSignature(1); // Sheet 1 Front: the title page and page 16, in Chapter 88.
    await book.expectManuscriptOpens(88);
    book.state().setRibbonTab('print');
    book.state().setActiveSheetIndex(2); // Sheet 2 Front: pages 3 and 14.
    await book.expectManuscriptOpens(86);
  });

  it('lets a later Quick Preview turn win over an earlier scroll in Manuscript', async () => {
    const book = await openPagedBook([SIXTEEN_PAGES]);
    const { state } = book;
    state().setRibbonTab('manuscript');
    state().setTextReadingBlock(state().projectGen, 1, 10);
    state().setRibbonTab('design');
    state().setPreviewSpreadPage(2);
    await state().compileActiveVolume();
    expect(state().activeSpreadPage).toBe(4);
    await book.expectManuscriptOpens(1, 4);
  });

  it('scrolls Manuscript on the next visit if the first one was left before its chapter arrived', async () => {
    const book = await openSixteenPages();
    const { client, state } = book;
    state().setActiveSpreadPage(11);
    const read = holdReply(client, 'readChapter', 2);
    state().setRibbonTab('manuscript');
    await read.entered;
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(11);
    read.release();
    await vi.waitFor(() => expect(state().activeChapter?.node_id).toBe(2));
    expect(state().pendingTextScrollBlock).toBeNull();
    await book.expectManuscriptOpens(2, 10);
  });

  it('stays on the same side of the same sheet when the backs stop printing', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    await book.showSheets(2);
    const version = state().structure!.state_version!;
    await state().updateImposition({ duplex_mode: 'fronts_only' });
    expect(state().structure?.state_version).toBeGreaterThan(version);
    await state().imposeActiveVolume();
    for (let pass = 0; pass < 2; pass += 1) {
      expect(state().activeSheetIndex).toBe(1);
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(3);
      state().setRibbonTab('print');
    }
    await book.expectManuscriptOpens(1);
  });

  it('keeps the page of the picked chapter when the side it shares is rendered again', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    await book.showSheets();
    await state().selectNode(3, false);
    expect(book.sideInView()).toBe('Sheet 2 back');
    expect(state().activeSpreadPage).toBe(13);
    await state().imposeActiveVolume();
    for (let pass = 0; pass < 2; pass += 1) {
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(13);
      state().setRibbonTab('print');
    }
  });

  it('returns to the sheet left in Print after Low Memory let its PDF go', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    state().setMemoryProfile('low_memory');
    await book.showSheets(4);
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(5);
    book.releaseSheets();
    await book.showSheets();
    expect(book.sideInView()).toBe('Sheet 3 front');
  });

  it('follows the selected chapter to its new pages when an earlier chapter is left out', async () => {
    const book = await openSixteenPages();
    const { engine, state } = book;
    await state().selectNode(3, false);
    state().setActiveSpreadPage(15);
    engine.books = [[[1], [2, 3, 8], [3, 9, 16]]];
    expect(await state().setNodeExcluded(1, true)).toBe(true);
    await book.showSheets();
    expect(state().activeSpreadPage).toBe(9);
    expect(book.sideInView()).toBe('Sheet 4 back');
  });

  it('goes to the new chapter after a split', async () => {
    const book = await openSixteenPages();
    const { engine, state } = book;
    await state().selectNode(1, true);
    state().setTextReadingBlock(state().projectGen, 1, 10);
    engine.books = [[[1, 3, 6], [100, 7, 10], [2, 11, 13], [3, 14, 16]]];
    expect(await state().splitChaptersAt([{ node_id: 1, block_index: 10 }])).toBe(true);
    expect(state().selectedNodeId).toBe(100);
    await book.showSheets();
    expect(state().activeSpreadPage).toBe(7);
    expect(book.sideInView()).toBe('Sheet 4 front');
  });

  it('goes to a first chapter picked on purpose, not to the title page of an untouched book', async () => {
    const book = await openSixteenPages();
    const { engine, state } = book;
    await state().selectNode(1, false);
    expect(state().activeSpreadPage).toBe(3);
    await book.showSheets();
    expect(state().activeSpreadPage).toBe(3);
    expect(book.sideInView()).toBe('Sheet 2 front');

    // Leaving Chapter 1 out makes the picked chapter the first one of the book.
    state().setRibbonTab('design');
    await state().selectNode(2, false);
    engine.books = [[[1], [2, 3, 8], [3, 9, 16]]];
    expect(await state().setNodeExcluded(1, true)).toBe(true);
    await book.showSheets();
    expect(state().activeSpreadPage).toBe(3);
    expect(book.sideInView()).toBe('Sheet 2 front');
  });

  it('reads a side turned to by hand from its first page, in Manuscript as in Design', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    const turnToSharedSide = async () => {
      await book.showSheets();
      await state().selectNode(3, false);
      expect(state().selectedNodeId).toBe(3);
      state().setActiveSheetIndex(0);
      state().setActiveSheetIndex(3); // Sheet 2 Back: pages 4 and 13.
    };
    await turnToSharedSide();
    await book.expectManuscriptOpens(1, 4);
    await turnToSharedSide();
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(4);

    // Without backs the view moves to the front of that sheet, and Design follows it.
    state().setRibbonTab('print');
    expect(state().activeSheetIndex).toBe(3);
    await state().updateImposition({ duplex_mode: 'fronts_only' });
    await state().imposeActiveVolume();
    expect(book.sideInView()).toBe('Sheet 2 front');
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(3);
  });

  it('lands on a chapter outside the page range once the range lets it print', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    await state().updateImposition({ page_range: '1-8' });
    state().setRibbonTab('design');
    await state().selectNode(3, false);
    expect(state().activeSpreadPage).toBe(13);
    await book.showSheets();
    expect(state().activeSheetIndex).toBe(0);
    await state().updateImposition({ page_range: null });
    await state().imposeActiveVolume();
    expect(book.sideInView()).toBe('Sheet 2 back');
  });

  it.each([
    { side: 'where two chapters share a page', selected: 2, index: 3, page: 4, opens: 1 },
    { side: 'that starts with front matter', selected: 1, index: 0, page: 1, opens: 3 },
  ])('opens the same chapter through Design as straight from Print on a side $side', async ({
    selected, index, page, opens,
  }) => {
    const book = await openSixteenPages([[1, 3, 4], [2, 4, 12], [3, 13, 16]]);
    const { state } = book;
    for (const throughDesign of [false, true]) {
      await book.showSheets();
      await state().selectNode(selected, false);
      state().setActiveSheetIndex(index);
      if (throughDesign) {
        state().setRibbonTab('design');
        expect(state().activeSpreadPage).toBe(page);
      }
      await book.expectManuscriptOpens(opens);
    }
  });

  it('keeps the selected chapter for a shared page turned to in Design', async () => {
    const book = await openSixteenPages([[1, 3, 4], [2, 4, 12], [3, 13, 16]]);
    await book.state().selectNode(2, false);
    book.state().setActiveSpreadPage(4);
    await book.expectManuscriptOpens(2);
  });

  it('drops a selection of paragraphs that a jump leaves outside the loaded window', async () => {
    const book = await openPagedBook([SIXTEEN_PAGES], { blocks: { 1: 500 } });
    const { state } = book;
    await state().compileActiveVolume();
    await state().selectNode(1, true);
    expect(state().activeChapter?.blocks[0]?.index).toBe(0);
    state().setTextSelection({ nodeId: 1, indices: [0, 1] });
    expect(state().textSelection).toEqual({ nodeId: 1, indices: [0, 1] });
    state().setRibbonTab('design');
    state().setActiveSpreadPage(8);
    state().setRibbonTab('manuscript');
    await vi.waitFor(() => expect(state().activeChapter?.blocks[0]?.index).toBeGreaterThan(1));
    expect(state().textSelection).toBeNull();
  });
});

describe('reading position while a chapter is still on its way', () => {
  it.each([
    { where: 'already loaded', open: 1, page: 3 },
    { where: 'read again', open: 3, page: 4 },
  ])('ignores an earlier pick that arrives after Manuscript moved to a chapter $where', async ({ open, page }) => {
    const book = await openSixteenPages();
    const { client, state } = book;
    await settleOn(book, open);
    state().setRibbonTab('design');
    const read = holdReply(client, 'readChapter', 2);
    const pick = state().selectNode(2, false);
    await read.entered;
    state().setActiveSpreadPage(page);
    await book.expectManuscriptOpens(1);
    read.release();
    await pick;
    expect(state().selectedNodeId).toBe(1);
    expect(state().activeChapter?.node_id).toBe(1);
  });

  it('never shows one chapter under the name of another during a jump to a page', async () => {
    const book = await openSixteenPages();
    const { client, state } = book;
    await settleOn(book, 2);
    state().setRibbonTab('design');
    const read = holdReply(client, 'readChapter', 1);
    const jump = state().jumpToPageChapter(4);
    await read.entered;
    expect(state()).toMatchObject({ selectedNodeId: 1, activeChapter: null });
    state().setTextReadingBlock(state().projectGen, 2, 5);
    read.release();
    await jump;
    expect(state().selectedNodeId).toBe(1);
    expect(state().activeChapter?.node_id).toBe(1);
    expect(state().pendingTextScrollBlock).toMatchObject({ nodeId: 1 });
  });
});

describe('reading position while new sheets are on their way', () => {
  /** On Sheet 2 Front with only its fronts to print next, and that PDF not here yet. */
  const holdFrontsOnly = async (book: PagedBook) => {
    const { client, state } = book;
    await book.showSheets(2);
    const sheets = holdReply(client, 'imposePdf');
    await state().updateImposition({ duplex_mode: 'fronts_only' });
    const pending = state().imposeActiveVolume();
    await sheets.entered;
    return async () => {
      sheets.release();
      await pending;
    };
  };

  it('moves Design once the sheets it was left for arrive', async () => {
    const book = await openSixteenPages();
    const { state } = book;
    await book.showSheets();
    state().setRibbonTab('design');
    state().setActiveSpreadPage(11);
    const deliver = await holdFrontsOnly(book);
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(11);
    await deliver();
    expect(state().activeSpreadPage).toBe(3);
  });

  it.each(['balanced', 'low_memory'] as const)(
    'moves Manuscript to the sheet left in Print, never to an old page of Design (%s)',
    async (profile) => {
      const book = await openSixteenPages();
      const { state } = book;
      state().setMemoryProfile(profile);
      await settleOn(book, 2);
      await book.showSheets();
      state().setRibbonTab('design');
      state().setActiveSpreadPage(11);
      const deliver = await holdFrontsOnly(book);
      state().setRibbonTab('design');
      expect(state().activeSpreadPage).toBe(11);
      if (profile === 'low_memory') book.releaseSheets();
      state().setRibbonTab('manuscript');
      expect(state()).toMatchObject({ selectedNodeId: 2, pendingTextScrollBlock: null });
      expect(state().activeChapter?.node_id).toBe(2);
      await deliver();
      expect(book.sideInView()).toBe('Sheet 2 front');
      await book.expectChapter(1, 0);
    },
  );

  it('gives up that move when the reader scrolls Manuscript first', async () => {
    const book = await openSixteenPages();
    const { client, state } = book;
    await book.showSheets();
    await settleOn(book, 2);
    const deliver = await holdFrontsOnly(book);
    state().setRibbonTab('manuscript');
    expect(state().activeChapter?.node_id).toBe(2);
    const read = holdReply(client, 'readChapter', 1);
    await deliver();
    await read.entered;
    expect(state().previewBusyLabel).not.toBeNull();
    state().setTextReadingBlock(state().projectGen, 2, 17);
    read.release();
    await vi.waitFor(() => expect(state().previewBusyLabel).toBeNull());
    expect(state()).toMatchObject({ selectedNodeId: 2, pendingTextScrollBlock: null });
    expect(state().activeChapter?.node_id).toBe(2);
    // Block 17 of Chapter 2 is on page 12. Chapter 1, the move given up, starts on page 3.
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(12);
  });
});

describe('sheet numbers kept after Low Memory lets the sheets go', () => {
  const openLowMemory = async () => {
    const book = await openSixteenPages();
    book.state().setMemoryProfile('low_memory');
    return book;
  };
  /** Leaves Print on `index`, with the PDF of its sheets gone. */
  const leaveSheets = async (book: PagedBook, index: number) => {
    const sheets = await book.showSheets(index);
    book.state().setRibbonTab('design');
    book.releaseSheets();
    return sheets;
  };

  it.each([
    { creep_mode: 'auto', then: 'the printer side alone' },
    // With manual creep a new paper thickness moves no page, so it is saved without a render.
    { creep_mode: 'manual', then: 'the printer side, then the paper' },
  ] as const)('stay on the same side when they go before a change of $then renders', async ({ creep_mode }) => {
    const book = await openLowMemory();
    const { client, state } = book;
    await state().updateImposition({ creep_mode });
    state().setActiveSpreadPage(11);
    await book.showSheets(2);
    vi.mocked(client.imposePdf).mockClear();
    await state().updateImposition({ duplex_mode: 'fronts_only' });
    if (creep_mode === 'manual') await state().updateImposition({ paper_caliper_mm: 0.14 });
    expect(state().reimposeOwed).toBe(true);
    state().setRibbonTab('design');
    expect(state().activeSpreadPage).toBe(11);
    book.releaseSheets();
    expect(client.imposePdf).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(state().reimposeOwed).toBe(false));
    expect(state().activeSheetIndex).toBe(1);
    expect(book.sideInView()).toBe('Sheet 2 front');
    expect(state().activeSpreadPage).toBe(3);
  });

  it.each([
    { side: 'Sheet 2 Front', index: 2, page: 3, opens: 1, block: 0 },
    { side: 'Sheet 1 Front, which starts with front matter', index: 0, page: 1, opens: 3, block: 15 },
  ])('still open the chapter of $side', async ({ index, page, opens, block }) => {
    const book = await openLowMemory();
    await settleOn(book, 2);
    await leaveSheets(book, index);
    expect(book.state()).toMatchObject({ activeSpreadPage: page, impositionPending: false, reimposeOwed: false });
    await book.expectManuscriptOpens(opens, block);
  });

  it('open nothing once the page range has changed', async () => {
    const book = await openLowMemory();
    const { client, state } = book;
    await settleOn(book, 2);
    await book.showSheets(2);
    const write = holdReply(client, 'setImposition');
    const change = state().updateImposition({ page_range: '9-16' });
    await write.entered;
    state().setRibbonTab('design');
    book.releaseSheets();
    write.release();
    expect(await change).toBe(true);
    expect(state()).toMatchObject({ impositionPending: false, reimposeOwed: false });
    await expectManuscriptStaysOn(book, 2);
  });

  it('open nothing from the moment a reset of the page range is saved', async () => {
    const book = await openLowMemory();
    const { client, state } = book;
    await state().updateImposition({ page_range: '9-16' });
    await settleOn(book, 1);
    expect((await leaveSheets(book, 0))?.plan?.source_page_indices).toEqual([8, 9, 10, 11, 12, 13, 14, 15]);
    const inspect = holdReply(client, 'inspectStructure');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await inspect.entered;
    await expectManuscriptStaysOn(book, 1);
    inspect.release();
    expect(await reset).toBe(true);
    expect(client.readChapter).not.toHaveBeenCalled();
  });

  it('count again for sheets rendered after the reset, even before the reset is done', async () => {
    const book = await openLowMemory();
    const { client, state } = book;
    await state().updateImposition({ page_range: '9-16' });
    await settleOn(book, 2);
    await leaveSheets(book, 0);
    const inspect = holdReply(client, 'inspectStructure');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await inspect.entered;
    expect((await leaveSheets(book, 2))?.plan?.total_sheets).toBe(4);
    expect(state().activeSpreadPage).toBe(3);
    inspect.release();
    expect(await reset).toBe(true);
    await book.expectManuscriptOpens(1, 0);
  });

  it.each([
    ['reset', '9-16', (s) => s.resetSettings({ imposition: ['page_range'] })],
    ['change', null, (s) => s.updateImposition({ page_range: '9-16' })],
  ] as Array<[string, string | null, (s: ReturnType<PagedBook['state']>) => Promise<boolean>]>)(
    'never come from sheets that a %s of the page range overtook',
    async (_, range, write) => {
      const book = await openLowMemory();
      const { client, state } = book;
      await state().updateImposition({ page_range: range });
      await settleOn(book, 1);
      state().setRibbonTab('print');
      book.releaseSheets();
      const late = holdReply(client, 'imposePdf');
      const sheets = state().imposeActiveVolume();
      await late.entered;
      expect(state().compileState).toBe('imposing');
      const inspect = holdReply(client, 'inspectStructure');
      const writing = write(state());
      await inspect.entered;
      late.release();
      expect(await sheets).toBeNull();
      expect(state()).toMatchObject({ imposedOutput: null, compileState: 'ready' });
      inspect.release();
      expect(await writing).toBe(true);
      await expectManuscriptStaysOn(book, 1);
    },
  );
});

describe('replies that arrive during a settings reset', () => {
  it('exports sheets of the whole book, not the ones made for the range just reset', async () => {
    const { client, state, showSheets, triggerDownload } = await openPagedBook([SIXTEEN_PAGES]);
    await state().updateImposition({ page_range: '9-16' });
    expect((await showSheets())?.pdfBytes).toEqual(pdfOf(8));
    const library = holdReply(client, 'checkLibrary');
    const exporting = state().requestExportPdf('imposed');
    await library.entered;
    const inspect = holdReply(client, 'inspectStructure');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await inspect.entered;
    expect(state().volumeSettings?.imposition.page_range).toBeNull();

    library.release();
    await exporting;
    expect(state().exportPreflight?.kind).toBe('imposed');
    expect(state().exportPreflight?.imposed?.output.plan?.total_sheets).toBe(4);
    expect(state().exportPreflight?.imposed?.output.pdfBytes).toEqual(pdfOf(16));
    await state().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    expect(triggerDownload.mock.calls[0]?.[0]).toEqual(pdfOf(16));
    inspect.release();
    expect(await reset).toBe(true);
  });

  const TWO_SHORT_BOOKS: PrintedChapter[][] = [[[1, 1, 8]], [[2, 1, 8]]];

  it('still renders Book 2 when the reset of Book 1 answers late', async () => {
    const { client, state, showSheets } = await openPagedBook(TWO_SHORT_BOOKS);
    await state().updateImposition({ page_range: '1-4' });
    const answer = holdReply(client, 'resetSettings');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await answer.entered;
    await state().selectVolume(2);
    await showSheets();
    expect(state().activeVolumeId).toBe(2);
    expect(state().imposedOutput?.imposition.duplex_mode).toBe('duplex');

    vi.mocked(client.imposePdf).mockClear();
    await state().updateImposition({ duplex_mode: 'fronts_only' });
    expect(state().reimposeOwed).toBe(true);
    answer.release();
    expect(await reset).toBe(true);
    await vi.waitFor(() => expect(state().reimposeOwed).toBe(false));
    expect(state().activeVolumeId).toBe(2);
    expect(vi.mocked(client.imposePdf).mock.calls.map(([volume]) => volume)).toContain(2);
    expect(state().imposedOutput?.imposition.duplex_mode).toBe('fronts_only');
  });

  it('stays busy for the first sheets of a reopened book when an older render of it lands', async () => {
    const { client, state, showSheets } = await openPagedBook(TWO_SHORT_BOOKS);
    await showSheets();
    const old = holdReply(client, 'imposePdf', 1);
    const oldSheets = state().imposeActiveVolume();
    await old.entered;
    await state().selectVolume(2);
    expect(state().activeVolumeId).toBe(2);
    expect(state().imposedOutput).not.toBeNull();

    const first = holdReply(client, 'imposePdf', 1);
    const reopen = state().selectVolume(1);
    await first.entered;
    expect(state()).toMatchObject({ activeVolumeId: 1, compileState: 'imposing' });
    expect(state().diagnostics).not.toBeNull();
    old.release();
    expect(await oldSheets).toBeNull();
    expect(state().compileState).toBe('imposing');
    first.release();
    await reopen;
    expect(state().compileState).toBe('ready');
    expect(state().imposedOutput).not.toBeNull();
  });

  it('renders a reopened book again when its first sheets were made before the reset', async () => {
    const { client, state, showSheets } = await openPagedBook(TWO_SHORT_BOOKS);
    await showSheets();
    await state().updateImposition({ page_range: '5-8' });
    await state().imposeActiveVolume();
    await state().selectVolume(2);
    const first = holdReply(client, 'imposePdf', 1);
    const reopen = state().selectVolume(1);
    await first.entered;
    const inspect = holdReply(client, 'inspectStructure');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await inspect.entered;
    first.release();
    await reopen;
    expect(state().imposedOutput).toBeNull();
    inspect.release();
    expect(await reset).toBe(true);
    await vi.waitFor(() => expect(state().imposedOutput?.plan?.total_sheets).toBe(2));
    expect(state().compileState).toBe('ready');
  });

  it('leaves the book unsaved when a save started before the reset was counted', async () => {
    const { client, state } = await openPagedBook(TWO_SHORT_BOOKS.slice(0, 1), { createClient: createShelfClient });
    expect(await state().updateImposition({ page_range: '5-8' })).toBe(true);
    expect(state()).toMatchObject({ structure: { undo_depth: 1 }, hasUnsavedChanges: true });
    const inspect = holdReply(client, 'inspectStructure');
    const reset = state().resetSettings({ imposition: ['page_range'] });
    await inspect.entered;
    expect(state().structure?.undo_depth).toBe(1);
    const save = holdReply(client, 'saveToBookshelf');
    const saving = state().saveToBookshelf();
    await save.entered;
    inspect.release();
    expect(await reset).toBe(true);
    expect(state().structure?.undo_depth).toBe(2);
    save.release();
    expect(await saving).toBe(false);
    expect(state().hasUnsavedChanges).toBe(true);
    await state().undo();
    expect(state()).toMatchObject({ structure: { undo_depth: 1 }, hasUnsavedChanges: true });
  });
});
