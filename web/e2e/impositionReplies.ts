import { expect, type Page } from '@playwright/test';
import type { SetImpositionArgs } from '../src/client/generated/core';

type Reply = Pick<SetImpositionArgs, 'patch'> & { ok: boolean };
type Hold = (start: () => Promise<void>, check: (reply: Reply) => Promise<void>) => Promise<void>;

/** Let the real write finish, then hold its acknowledgment while the binder keeps working. */
export async function withImpositionReplies(page: Page, run: (hold: Hold) => Promise<void>) {
  const monitor = await page.evaluateHandle(() => {
    const replies: Reply[] = [];
    const send = window.fetch;
    const post = Worker.prototype.postMessage;
    let pending: Promise<void> | undefined;
    let release: () => void;
    let restoreReceiver: (() => void) | undefined;
    if (document.querySelector('[data-quire-runtime="local_native"]')) {
      window.fetch = async (...args) => {
        const response = await send(...args);
        const [url, init] = args;
        if (typeof url === 'string' && url.endsWith('/mcp') && typeof init?.body === 'string') {
          const { params } = JSON.parse(init.body) as { params?: { name: string; arguments: SetImpositionArgs } };
          if (params?.name === 'set_imposition') {
            const reply = await response.clone().json();
            replies.push({ patch: params.arguments.patch, ok: response.ok && reply.result?.isError === false });
            await pending;
          }
        }
        return response;
      };
    } else {
      const writes = new Map<number, SetImpositionArgs>();
      Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
        const msg = args[0] as { id: number; method: string; args?: { set_imposition?: SetImpositionArgs }[] };
        const write = msg?.method === 'command' && msg.args?.[0]?.set_imposition;
        if (write) {
          writes.set(msg.id, write);
          if (!restoreReceiver) {
            // A new message listener can run after the client's handler, even in capture mode.
            const receive = this.onmessage;
            if (!receive) throw new Error('Missing worker reply handler');
            this.onmessage = (event) => {
              const sent = writes.get(event.data.id);
              if (sent) {
                writes.delete(event.data.id);
                replies.push({ patch: sent.patch, ok: event.data.ok });
                if (pending) return pending.then(() => receive.call(this, event));
              }
              return receive.call(this, event);
            };
            restoreReceiver = () => { this.onmessage = receive; };
          }
        }
        post.apply(this, args as Parameters<Worker['postMessage']>);
      };
    }
    return {
      replies,
      hold() {
        pending = new Promise<void>((resolve) => { release = resolve; });
        return replies.length;
      },
      resume() {
        pending = undefined;
        release();
      },
      restore() {
        restoreReceiver?.();
        window.fetch = send;
        Worker.prototype.postMessage = post;
      },
    };
  });
  const replies = () => monitor.evaluate((m) => m.replies);
  try {
    await run(async (start, check) => {
      const count = await monitor.evaluate((m) => m.hold());
      try {
        await start();
        await expect.poll(replies, { message: 'Expected a real set_imposition reply' }).toHaveLength(count + 1);
        await check((await replies())[count]);
      } finally {
        await monitor.evaluate((m) => m.resume());
      }
    });
    return await replies();
  } finally {
    await monitor.evaluate((m) => m.restore());
    await monitor.dispose();
  }
}
