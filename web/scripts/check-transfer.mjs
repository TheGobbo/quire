#!/usr/bin/env node
/**
 * Gates what a first visit downloads from `web/dist`, in compressed bytes.
 *
 * Each page counts the files its HTML names (scripts, module preloads, styles, font preloads) and
 * the images those styles name. Vite lists every static import of an entry there, so a lazy dialog
 * that slips into the entry chunk shows up. The Studio also counts its worker and the book fonts
 * the worker fetches before the first book opens. Fonts named only in a style are left out: the
 * browser fetches them by the characters and weights on screen. The WASM binary has its own limit
 * in `build-wasm.mjs`; it is reported here and not gated, because the web CI job builds it
 * unoptimized.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const KIB = 1024;

/**
 * Gzip ceilings in KiB: a page over `warnKib` is reported, one over `failKib` fails the build. The
 * gap leaves room for branches that grow the page at the same time. Lower both after a change that
 * shrinks the page. Raise them only for a feature that has to load before the first click, and say
 * so in the commit.
 */
const PAGES = [
  { name: 'landing', html: 'index.html', worker: false, warnKib: 445, failKib: 470 },
  { name: 'studio', html: 'studio.html', worker: true, warnKib: 1445, failKib: 1520 },
];

/** Formats that are compressed already; a server sends them as they are. */
const STORED = new Set(['.woff2', '.png', '.webp', '.jpg', '.mp3']);

function transferBytes(distDir, file) {
  const bytes = fs.readFileSync(path.join(distDir, file));
  return STORED.has(path.extname(file)) ? bytes.length : gzipSync(bytes, { level: 9 }).length;
}

/** Local files a browser fetches while it parses `html`, without links the reader has to follow. */
export function pageFiles(html) {
  const files = new Set();
  for (const [tag] of html.matchAll(/<(?:script|link|img)\b[^>]*>/gi)) {
    if (tag.startsWith('<link') && !/rel="(?:stylesheet|modulepreload|preload)"/i.test(tag)) continue;
    // A lazy image waits until the reader scrolls to it.
    if (/loading="lazy"/i.test(tag)) continue;
    const url = tag.match(/\b(?:src|href)="(\/[^"?#]+)/i)?.[1];
    if (url) files.add(url.slice(1));
  }
  return [...files];
}

/** Local images a style names. */
export function styleImages(css) {
  const urls = [...css.matchAll(/url\(\s*["']?\/([^"')?#]+\.(?:svg|png|webp|avif|jpe?g|gif))/gi)];
  return [...new Set(urls.map((match) => match[1]))];
}

/** The worker chunk and the book fonts it names. */
function workerFiles(distDir) {
  const assets = fs.readdirSync(path.join(distDir, 'assets'));
  const worker = assets.find((name) => /^quire\.worker-.*\.js$/.test(name));
  if (!worker) throw new Error('web/dist has no Studio worker chunk; run `make front` first');
  const code = fs.readFileSync(path.join(distDir, 'assets', worker), 'utf8');
  const fonts = [...code.matchAll(/["'`]\/(fonts\/[^"'`]+\.(?:ttf|otf|ttc|woff2?))["'`]/g)].map((match) => match[1]);
  if (fonts.length === 0) throw new Error('the Studio worker names no book font');
  return [`assets/${worker}`, ...new Set(fonts)];
}

function measureTransfer(distDir) {
  const read = (file) => fs.readFileSync(path.join(distDir, file), 'utf8');
  return PAGES.map(({ html, worker, ...page }) => {
    const named = pageFiles(read(html));
    const images = named.filter((file) => file.endsWith('.css')).flatMap((file) => styleImages(read(file)));
    const files = [...new Set([html, ...named, ...images, ...(worker ? workerFiles(distDir) : [])])].map(
      (file) => ({ file, bytes: transferBytes(distDir, file) }),
    );
    return { ...page, files, kib: files.reduce((sum, { bytes }) => sum + bytes, 0) / KIB };
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const distDir = path.resolve(process.argv[2] ?? path.join(path.dirname(fileURLToPath(import.meta.url)), '../dist'));
  const pages = measureTransfer(distDir);
  for (const { name, files, kib, warnKib, failKib } of pages) {
    console.log(
      `[quire-transfer] ${name}: ${kib.toFixed(1)} KiB in ${files.length} files (fails above ${failKib} KiB)`,
    );
    if (kib <= warnKib) continue;
    if (kib <= failKib) {
      console.warn(`[quire-transfer] WARNING: ${name} is over ${warnKib} KiB and near its first-visit budget.`);
      continue;
    }
    process.exitCode = 1;
    console.error(`[quire-transfer] ERROR: ${name} is over its first-visit budget. Largest files:`);
    for (const { file, bytes: size } of files.toSorted((a, b) => b.bytes - a.bytes).slice(0, 8)) {
      console.error(`  ${(size / KIB).toFixed(1).padStart(8)} KiB  ${file}`);
    }
  }
  const wasm = fs.readdirSync(path.join(distDir, 'assets')).find((name) => /^quire_wasm_bg-.*\.wasm$/.test(name));
  if (wasm) {
    const raw = fs.statSync(path.join(distDir, 'assets', wasm)).size;
    console.log(
      `[quire-transfer] WASM, gated by build-wasm.mjs: ${(transferBytes(distDir, `assets/${wasm}`) / KIB).toFixed(1)} KiB compressed, ${(raw / KIB).toFixed(1)} KiB raw`,
    );
  }
}
