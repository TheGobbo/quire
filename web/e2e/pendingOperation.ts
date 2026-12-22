import { expect, type Page } from '@playwright/test';
import type { CoreCommand, TypographyPatch } from '../src/client/generated/core';

/** Pause delivery to the engine. Check UI state only once the intended request is queued. */
export async function whilePending(
  page: Page,
  request: { chapters: number } | 'scan' | 'split' | 'organize' | 'partition' | 'preset'
    | 'import' | 'preview' | 'compile' | 'combine' | 'manuscript' | 'archive' | 'save' | 'undo' | 'bookTitle',
  start: () => Promise<void>,
  check: () => Promise<void>,
) {
  const operation = typeof request === 'string' ? request : 'chapters';
  const chapterCount = typeof request === 'string' ? 0 : request.chapters;
  const gate = await page.evaluateHandle(({ operation, chapterCount }) => {
    const queued: (() => void)[] = [];
    const post = Worker.prototype.postMessage;
    const send = window.fetch;
    if (document.querySelector('[data-quire-runtime="local_native"]')) {
      window.fetch = async (...args) => {
        const [url, init] = args;
        const route = typeof url === 'string' ? /\/(mcp|api\/smart-typography)$/.exec(url)?.[1] : undefined;
        if (route && typeof init?.body === 'string') {
          type Fields = { tree_limit?: number; dry_run?: boolean; include_system_fonts?: boolean; patch?: TypographyPatch };
          const body = JSON.parse(init.body) as Fields & { params?: { name: string; arguments: Fields } };
          // A route of its own takes the arguments as its whole body.
          const name = route === 'mcp' ? body.params?.name : route;
          const fields = route === 'mcp' ? body.params?.arguments : body;
          const hold = {
            chapters: name === 'inspect_structure' && (fields?.tree_limit ?? 0) >= chapterCount,
            undo: name === 'undo',
            bookTitle: name === 'set_typography' && !fields?.dry_run && typeof fields?.patch?.title === 'string',
            organize: name === 'update_node' || name === 'group_nodes',
            partition: name === 'set_explicit_splits' && !fields?.dry_run,
            preset: name === 'export_preset',
            import: name === 'import_source',
            preview: name === 'preview_chapter',
            compile: name === 'compile_book',
            combine: name === 'import_manuscripts',
            manuscript: name === 'export_manuscript',
            save: name === 'save_to_bookshelf',
            archive: name === 'save_project_archive' && fields?.include_system_fonts,
            split: name === 'set_explicit_splits' && fields?.dry_run,
            scan: name === 'api/smart-typography' && fields?.dry_run,
          }[operation];
          if (hold) await new Promise<void>((resolve) => queued.push(resolve));
        }
        return send(...args);
      };
    } else {
      Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
        const message = args[0] as { method?: string; args?: CoreCommand[] };
        const cmd = message?.method === 'command' ? message.args?.[0] : undefined;
        const action = typeof cmd === 'object' ? cmd : undefined;
        const splits = action && 'set_physical_splits' in action ? action.set_physical_splits : undefined;
        const explicit = splits && 'explicit' in splits ? splits.explicit : undefined;
        const edit = action && 'edit_text' in action ? action.edit_text : undefined;
        const hold = {
          chapters: action && 'inspect_structure' in action && action.inspect_structure.tree_limit >= chapterCount,
          undo: cmd === 'undo' || (action && 'undo_at' in action),
          bookTitle: action && 'set_typography' in action && !action.set_typography.dry_run &&
            typeof action.set_typography.patch.title === 'string',
          organize: action && 'organize_literary' in action,
          partition: explicit?.dry_run === false,
          preset: action && 'export_preset' in action,
          import: message?.method === 'importManuscript',
          preview: action && 'preview_chapter' in action,
          compile: message?.method === 'compileBook',
          combine: message?.method === 'importManuscripts',
          manuscript: message?.method === 'exportManuscript',
          save: message?.method === 'exportProjectArchive',
          archive: message?.method === 'exportProjectArchive',
          split: explicit?.dry_run,
          scan: edit && 'smart_typography' in edit && edit.smart_typography.dry_run,
        }[operation];
        const deliver = () => post.apply(this, args as Parameters<Worker['postMessage']>);
        if (hold) queued.push(deliver);
        else deliver();
      };
    }
    return {
      queued,
      release() {
        window.fetch = send;
        Worker.prototype.postMessage = post;
        queued.forEach((deliver) => deliver());
      },
    };
  }, { operation, chapterCount });
  try {
    await start();
    await expect.poll(() => gate.evaluate((g) => g.queued.length), {
      message: `Expected a pending ${operation} request`,
    }).toBeGreaterThan(0);
    await check();
  } finally {
    await gate.evaluate((g) => g.release());
    await gate.dispose();
  }
}
