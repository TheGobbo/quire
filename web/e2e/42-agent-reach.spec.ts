import { type Download, expect, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf } from './fixtures';
import { importEpubFromWelcome, importPdfFromWelcome, openStudio } from './helpers';

interface AgentComponent {
  ref: string;
  component: string;
  label?: string;
  value?: unknown;
  checked?: boolean;
  open?: boolean;
  disabled?: boolean;
  buttons?: string[];
  actions: string[];
}

interface ActStep {
  ref: string;
  action: string;
  args?: unknown[];
}

interface ActResult {
  ok: boolean;
  error?: { step: number; message: string };
  steps: Array<{ step: number; ref: string }>;
}

interface AgentBridge {
  snapshot: () => AgentComponent[];
  query: (q: { text?: string; within?: string }) => Promise<AgentComponent[] | { error: string }>;
  act: (input: { steps: ActStep[] }) => Promise<ActResult>;
}

/** Drives the Studio only through `window.__quireAgent`, the way an agent would. */
class Agent {
  constructor(readonly page: Page) {}

  snapshot(): Promise<AgentComponent[]> {
    return this.page.evaluate(() =>
      (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.snapshot(),
    );
  }

  tryAct(steps: ActStep[]): Promise<ActResult> {
    return this.page.evaluate(
      (s) => (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.act({ steps: s }),
      steps,
    );
  }

  /** Runs the steps and returns the ref each one resolved to. */
  async act(...steps: ActStep[]): Promise<string[]> {
    const result = await this.tryAct(steps);
    expect(result.error?.message ?? null, JSON.stringify(steps)).toBeNull();
    expect(result.ok).toBe(true);
    return result.steps.map((s) => s.ref);
  }

  async component(ref: string): Promise<AgentComponent | undefined> {
    return (await this.snapshot()).find((c) => c.ref === ref);
  }

  /** The ref of the open dialog titled `title`, once its body shows `button`. */
  async dialog(title: string, button: string): Promise<string> {
    let ref = '';
    await expect
      .poll(async () => {
        const open = (await this.snapshot()).find(
          (c) =>
            c.component === 'dialog' &&
            c.open === true &&
            c.label === title &&
            (c.buttons ?? []).some((b) => b.startsWith(button)),
        );
        ref = open?.ref ?? '';
        return ref;
      })
      .not.toBe('');
    return ref;
  }

  /** Closes the dialog with its footer's Close or Cancel button. */
  async close(dialogRef: string) {
    const buttons = (await this.component(dialogRef))?.buttons ?? [];
    const exit = ['Close', 'Cancel'].find((b) => buttons.includes(b));
    expect(exit, `${dialogRef} buttons: ${buttons.join(', ')}`).toBeDefined();
    await this.act({ ref: dialogRef, action: 'press', args: [exit] });
    await expect.poll(async () => (await this.component(dialogRef))?.open ?? false).toBe(false);
  }

  /** The label of the enabled `Export …` button, which names the chosen format. */
  async exportButton(): Promise<string | undefined> {
    return (await this.snapshot()).find(
      (c) => c.component === 'button' && !c.disabled && /^Export\s/.test(c.label ?? ''),
    )?.label;
  }

  /** Presses `button` and returns the file it downloads, through the print check if one opens. */
  async download(button: string): Promise<Download> {
    let file: Download | null = null;
    const downloaded = this.page.waitForEvent('download', { timeout: 90_000 }).then((d) => {
      file = d;
      return d;
    });
    await this.act({ ref: button, action: 'press' });
    let checkRef = '';
    await expect
      .poll(
        async () => {
          if (file) return 'downloaded';
          const check = (await this.snapshot()).find(
            (c) => c.component === 'dialog' && c.open === true && (c.buttons ?? []).includes('Download'),
          );
          checkRef = check?.ref ?? '';
          return checkRef ? 'print check' : '';
        },
        { timeout: 90_000 },
      )
      .not.toBe('');
    if (!file) await this.act({ ref: checkRef, action: 'press', args: ['Download'] });
    return downloaded;
  }
}

/** Opens File > Export and returns the dialog's ref once its format choices are in. */
async function openExport(agent: Agent): Promise<string> {
  await agent.act({ ref: 'File > Export', action: 'press' });
  return agent.dialog('Export', 'Quire book');
}

/**
 * Chooses a format card in the Export dialog and waits for the export button to name it. The cards
 * and the options section tabs are plain buttons: the bridge lists them under the dialog's
 * `buttons`, and the dialog's `press` takes one by its text.
 */
async function chooseFormat(agent: Agent, dialogRef: string, format: string, submit: string) {
  await agent.act({ ref: dialogRef, action: 'press', args: [format] });
  await expect.poll(() => agent.exportButton(), format).toBe(submit);
}

/** Opens Impose & Sewing Options from the Impose ribbon on `section`. */
async function openImposeSection(agent: Agent, section: string): Promise<string> {
  await agent.act({ ref: 'Impose Options', action: 'press' });
  const dialog = await agent.dialog('Impose & Sewing Options', section);
  await agent.act({ ref: dialog, action: 'press', args: [section] });
  return dialog;
}

/** Exports `format` from File > Export and returns the downloaded file's name. */
async function exportFile(agent: Agent, format: string, submit: string): Promise<string> {
  const dialog = await openExport(agent);
  await chooseFormat(agent, dialog, format, submit);
  const file = await agent.download(submit);
  await expect.poll(async () => (await agent.component(dialog))?.open ?? false).toBe(false);
  return file.suggestedFilename();
}

/** Flips a printed-mark switch in Impose Options and reads it back. */
async function flipMark(agent: Agent, mark: string) {
  const dialog = await openImposeSection(agent, 'Printed marks');
  const [ref] = await agent.act({ ref: `Printed marks > ${mark}`, action: 'setChecked', args: [true] });
  expect((await agent.component(ref))?.checked).toBe(true);
  await agent.act({ ref, action: 'setChecked', args: [false] });
  expect((await agent.component(ref))?.checked).toBe(false);
  await agent.close(dialog);
}

/** Sets a field in a section of Page & Paper and reads it back. */
async function setPagePaper(agent: Agent, field: string, value: unknown, section = 'Paper & Fit') {
  await agent.act({ ref: 'Page & Paper', action: 'press' });
  const dialog = await agent.dialog('Page & Paper', section);
  await agent.act({ ref: dialog, action: 'press', args: [section] });
  const [ref] = await agent.act({ ref: field, action: 'setValue', args: [value] });
  expect((await agent.component(ref))?.value).toBe(value);
  await agent.close(dialog);
}

/** Presses a ribbon button and closes the dialog it opens once its body is in. */
async function openAndClose(agent: Agent, button: string) {
  const before = new Set((await agent.snapshot()).filter((c) => c.component === 'dialog').map((c) => c.ref));
  await agent.act({ ref: button, action: 'press' });
  let dialog = '';
  await expect
    .poll(async () => {
      const opened = (await agent.snapshot()).find(
        (c) =>
          c.component === 'dialog' &&
          c.open === true &&
          !before.has(c.ref) &&
          (c.buttons ?? []).includes('Close'),
      );
      dialog = opened?.ref ?? '';
      return dialog;
    })
    .not.toBe('');
  await agent.close(dialog);
}

/**
 * Every command the File, Impose and Typeset ribbons held before they were regrouped, and the
 * agent path that reaches it now: a step by visible label from a ribbon control, then the dialog
 * that control opens.
 */
const RIBBON_REACH: ReadonlyArray<{ was: string; reach: (agent: Agent) => Promise<void> }> = [
  {
    was: 'File > Download a copy (.quire)',
    reach: async (agent) => {
      expect(await exportFile(agent, 'Quire book', 'Export .quire')).toMatch(/\.quire$/);
    },
  },
  {
    was: 'File > Reading PDF',
    reach: async (agent) => {
      expect(await exportFile(agent, 'Reading PDF', 'Export PDF')).toMatch(/\.pdf$/);
    },
  },
  {
    was: 'File > Export Source (EPUB, Word, Markdown, Typst)',
    reach: async (agent) => {
      const dialog = await openExport(agent);
      for (const [format, submit] of [
        ['EPUB 3.3', 'Export EPUB 3'],
        ['Word / Affinity', 'Export .docx'],
        ['Markdown', 'Export Markdown'],
        ['Typst source', 'Export Typst'],
      ] as const) {
        await chooseFormat(agent, dialog, format, submit);
      }
      await agent.close(dialog);
    },
  },
  { was: 'File > Assets', reach: (agent) => openAndClose(agent, 'Fonts & Ornaments') },
  { was: 'File > Bookshelf', reach: (agent) => openAndClose(agent, 'Bookshelf') },
  { was: 'Impose > Fold marks', reach: (agent) => flipMark(agent, 'Fold') },
  { was: 'Impose > Trim marks', reach: (agent) => flipMark(agent, 'Trim') },
  { was: 'Impose > Collation marks', reach: (agent) => flipMark(agent, 'Collation') },
  {
    was: 'Impose > Calibration',
    reach: async (agent) => {
      const dialog = await openImposeSection(agent, 'Printer & duplex');
      const file = await agent.download('Download Calibration Sheet');
      expect(file.suggestedFilename()).toMatch(/calibration.*\.pdf$/);
      await agent.close(dialog);
    },
  },
  {
    was: 'Impose > Printer mode',
    reach: async (agent) => {
      const [ref] = await agent.act({ ref: 'Printer mode', action: 'setValue', args: ['manual_duplex'] });
      expect((await agent.component(ref))?.value).toBe('manual_duplex');
    },
  },
  {
    was: 'Impose > Duplex flip',
    reach: async (agent) => {
      const [ref] = await agent.act({ ref: 'Duplex flip', action: 'setValue', args: ['short_edge'] });
      expect((await agent.component(ref))?.value).toBe('short_edge');
    },
  },
  { was: 'Typeset > Trim size', reach: (agent) => setPagePaper(agent, 'Page size', 'pocket') },
  { was: 'Typeset > Inner margin', reach: (agent) => setPagePaper(agent, 'Inner margin', 20, 'Margins') },
  { was: 'Typeset > Outer margin', reach: (agent) => setPagePaper(agent, 'Outer margin', 15, 'Margins') },
  { was: 'Typeset > Top margin', reach: (agent) => setPagePaper(agent, 'Top margin', 17, 'Margins') },
  { was: 'Typeset > Bottom margin', reach: (agent) => setPagePaper(agent, 'Bottom margin', 19, 'Margins') },
];

test.describe('Agent reach from the ribbon', () => {
  test('every command the ribbon held before its regrouping stays in reach of act()', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 860 });
    const epub = buildSampleEpub({ title: 'Reach', chapters: 2, paragraphsPerChapter: 6 });
    await importEpubFromWelcome(page, 'reach.epub', epub, 'Reach');
    const agent = new Agent(page);
    for (const { was, reach } of RIBBON_REACH) {
      await test.step(was, () => reach(agent));
    }
  });

  test('an imported PDF keeps only the .quire export, and act() is refused the other choices', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importPdfFromWelcome(page, 'reach.pdf', buildSamplePdf({ title: 'Reach Scan' }), 'Reach Scan');
    const agent = new Agent(page);
    const dialog = await openExport(agent);
    expect(await agent.exportButton()).toBe('Export .quire');
    for (const format of ['Reading PDF', 'EPUB 3.3', 'Word / Affinity', 'Markdown', 'Typst source']) {
      const refused = await agent.tryAct([{ ref: dialog, action: 'press', args: [format] }]);
      expect(refused.ok, format).toBe(false);
      expect(refused.error?.message, format).toMatch(/disabled/);
      expect(await agent.exportButton(), format).toBe('Export .quire');
    }
    await agent.close(dialog);
  });
});
