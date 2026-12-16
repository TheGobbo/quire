import { readdirSync, readFileSync } from 'node:fs';
import type { Browser } from '@playwright/test';

/** Peak resident MiB of the process running the engine, or null off Linux. */
export async function enginePeakMib(browser: Browser, nativeUrl: string | null): Promise<number | null> {
  if (process.platform !== 'linux') return null;
  const peak = (pid: number | string) => {
    const status = readFileSync(`/proc/${pid}/status`, 'utf8');
    return Math.round(Number(/VmHWM:\s+(\d+)/.exec(status)?.[1] ?? 0) / 1024);
  };
  if (nativeUrl) {
    const port = new URL(nativeUrl).port;
    for (const pid of readdirSync('/proc').filter((name) => /^\d+$/.test(name))) {
      try {
        const args = readFileSync(`/proc/${pid}/cmdline`, 'utf8').split('\0');
        if (args[1] === 'serve' && args.includes(port)) return peak(pid);
      } catch {
        // The process ended, or belongs to another user.
      }
    }
    return null;
  }
  const session = await browser.newBrowserCDPSession();
  const { processInfo } = await session.send('SystemInfo.getProcessInfo');
  await session.detach();
  return Math.max(...processInfo.filter((p) => p.type === 'renderer').map((p) => peak(p.id)));
}
