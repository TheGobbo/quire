import { describe, expect, it } from 'vitest';
import { pageFiles, styleImages } from '../../scripts/check-transfer.mjs';

describe('first-visit transfer budget', () => {
  it('counts what a browser fetches while it parses the page, once each', () => {
    expect(
      pageFiles(`
        <script src="/theme-init.js"></script>
        <script type="module" crossorigin src="/assets/studio-a1.js"></script>
        <link rel="modulepreload" crossorigin href="/assets/react-b2.js">
        <link rel="stylesheet" href="/assets/studio-c3.css">
        <link rel="preload" as="font" href="/fonts/ui.woff2?v=3">
        <link rel="stylesheet" href="/assets/studio-c3.css">
        <img src="/screenshots/spread.webp" alt="">`),
    ).toEqual([
      'theme-init.js',
      'assets/studio-a1.js',
      'assets/react-b2.js',
      'assets/studio-c3.css',
      'fonts/ui.woff2',
      'screenshots/spread.webp',
    ]);
  });

  it('leaves out lazy images, page links and other sites', () => {
    expect(
      pageFiles(`
        <a href="/studio">Open</a>
        <link rel="canonical" href="/studio">
        <img loading="lazy" src="/screenshots/octavo.webp" alt="">
        <img src="https://example.com/badge.png" alt="">`),
    ).toEqual([]);
  });

  it('counts the images a style names, but not its fonts or inline data', () => {
    expect(
      styleImages(
        'a{background:url(/assets/mark-a1.svg)}b{background:url("/assets/mark-a1.svg?v=2")}' +
          '@font-face{src:url(/fonts/ui.woff2)}i{mask:url(data:image/svg+xml,%3Csvg/%3E)}',
      ),
    ).toEqual(['assets/mark-a1.svg']);
  });
});
