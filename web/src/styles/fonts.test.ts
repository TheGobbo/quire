import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const fontsCss = readFileSync(path.join(WEB_ROOT, 'src/styles/fonts.css'), 'utf8');
const swJs = readFileSync(path.join(WEB_ROOT, 'public/sw.js'), 'utf8');
const studioHtml = readFileSync(path.join(WEB_ROOT, 'studio.html'), 'utf8');

describe('self-hosted Studio font contracts', () => {
  it('resolves every @font-face asset to a bundled file in public/fonts/ and precaches it in sw.js', () => {
    const urls = [...fontsCss.matchAll(/url\(['"]([^'"]+)['"]\)/g)].map((m) => m[1]);
    expect(urls.length).toBeGreaterThanOrEqual(10);

    for (const url of urls) {
      expect(url.startsWith('/fonts/'), `font URL must be self-hosted under /fonts/: ${url}`).toBe(true);
      const diskPath = path.join(WEB_ROOT, 'public', url.slice(1));
      expect(existsSync(diskPath), `missing font binary on disk: ${diskPath}`).toBe(true);
      expect(swJs, `sw.js missing precache entry for ${url}`).toContain(`'${url}'`);
    }
  });

  it('ships license files beside all three bundled font families and preloads the UI face', () => {
    for (const file of ['LICENSE.txt', 'LICENSE-ibm-plex-sans.txt', 'LICENSE-tinos.txt']) {
      expect(existsSync(path.join(WEB_ROOT, 'public/fonts', file)), `missing ${file}`).toBe(true);
    }
    const preloads = [...studioHtml.matchAll(/<link\s+rel="preload"\s+href="(\/fonts\/[^"]+)"/g)].map(
      (m) => m[1],
    );
    expect(preloads.length).toBeGreaterThanOrEqual(1);
    for (const url of preloads) {
      expect(existsSync(path.join(WEB_ROOT, 'public', url.slice(1))), `missing preload ${url}`).toBe(true);
    }
  });
});
