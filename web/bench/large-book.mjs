#!/usr/bin/env node
/**
 * Writes the 3,000-chapter EPUB that `make bench` times, and prints its path.
 *
 * The shape follows two finished web serials measured from their EPUBs: 1,432 chapters with
 * 2.73 million words, and 2,334 chapters with 4.88 million. Chapters there have a median of about
 * 1,900 words, and paragraphs a median of 21 and a mean of 26. This book keeps the paragraph
 * lengths and lands at about 4.5 million words, under the importer's limit of 5 million.
 *
 * The text is generated from a fixed seed, so every machine and every commit times the same bytes.
 * Change `FIXTURE_VERSION` with the text, and record a new baseline.
 */
import { Buffer } from 'node:buffer';
import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildZip } from '../e2e/fixtures.ts';

const FIXTURE_VERSION = 1;
const CHAPTERS = 3000;
const PARTS = 8;
const TITLE = 'The Salt Road Ledger';

const BENCH_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '../../target/bench');
const LARGE_BOOK_PATH = resolve(BENCH_DIR, `large-book-v${FIXTURE_VERSION}.epub`);

/** Most frequent first: the pick below favours the front of the list, as running prose does. */
const WORDS = (
  'the and of to a in his was he that it her with had for not but as on at she they him from ' +
  'one all were there this out then into up what been who over no down if back when could only ' +
  'before now about through time eyes hand still even more like again know where after just two ' +
  'door old long head light night felt first way while something voice long dark once under face ' +
  'without against himself because almost another though street looked moment city nothing same ' +
  'power away between little around lantern slowly water quiet people stood turned whole behind ' +
  'already thought silent suddenly blood toward stone heavy river cold across understood window ' +
  'several figure master strange distance expression carefully captain merchant shadow breath ' +
  'followed corridor question answered beneath glanced servant ancient morning letter whispered ' +
  'weather curtain market harbour company remembered immediately mountain gradually ceremony ' +
  'extraordinary mysterious disappeared manuscript possibility circumstances determination ' +
  'conversation surrounding consciousness responsibility unfortunately investigation apprentice ' +
  'cathedral candlelight bookbinder parchment observation underground transformation neighbour'
).split(' ');
const NAMES = ['Marrick', 'Ysolde', 'Tobiah', 'Anselm', 'Fenwick', 'Odalys', 'Corvane', 'Hesper'];
const TITLE_NOUNS = ['Ledger', 'Lantern', 'Harbour', 'Oath', 'Crossing', 'Mirror', 'Tide', 'Archive'];
const TITLE_ADJECTIVES = ['Silent', 'Borrowed', 'Seventh', 'Salted', 'Hidden', 'Broken', 'Distant'];

/** Mulberry32: small, seeded, and the same on every platform. */
function seededRandom(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const pick = (random, list) => list[Math.floor(random() * list.length)];

function word(random) {
  if (random() < 0.03) return pick(random, NAMES);
  const raw = WORDS[Math.floor(random() ** 2.2 * WORDS.length)];
  return random() < 0.012 ? `<em>${raw}</em>` : raw;
}

function sentence(random, length) {
  const words = Array.from({ length }, () => word(random));
  if (length > 9) words[Math.floor(length / 2)] += ',';
  const text = words.join(' ');
  const opening = text.startsWith('<em>') ? 4 : 0;
  return text.slice(0, opening) + text[opening].toUpperCase() + text.slice(opening + 1);
}

function paragraph(random) {
  // Skewed right like the measured books: many short lines of dialogue, a tail past 60 words.
  const target = Math.max(4, Math.round(21 * Math.exp((random() + random() + random() - 1.5) * 1.35)));
  const spoken = random() < 0.35;
  const sentences = [];
  let words = 0;
  while (words < target) {
    const length = Math.min(target - words + 3, 5 + Math.floor(random() * 15));
    sentences.push(`${sentence(random, length)}${random() < 0.08 ? '?' : '.'}`);
    words += length;
  }
  if (spoken) sentences[0] = `“${sentences[0]}”`;
  return { html: `<p>${sentences.join(' ')}</p>`, words };
}

function chapter(random, number) {
  const target = Math.round(1500 * (0.65 + 0.7 * ((random() + random()) / 2)));
  const title = `Chapter ${number}: The ${pick(random, TITLE_ADJECTIVES)} ${pick(random, TITLE_NOUNS)}`;
  const body = [];
  let words = 0;
  while (words < target) {
    if (words > target / 2 && random() < 0.01) body.push('<hr/>');
    const next = paragraph(random);
    body.push(next.html);
    words += next.words;
  }
  return {
    title,
    xhtml:
      '<?xml version="1.0" encoding="UTF-8"?>\n' +
      '<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en">\n' +
      `<head><title>${title}</title><link rel="stylesheet" type="text/css" href="book.css"/></head>\n` +
      `<body>\n<h1>${title}</h1>\n${body.join('\n')}\n</body>\n</html>`,
  };
}

function buildLargeBook() {
  const random = seededRandom(20261129);
  const text = (value) => Buffer.from(value, 'utf8');
  const chapters = Array.from({ length: CHAPTERS }, (_, i) => chapter(random, i + 1));
  const file = (i) => `chapter-${String(i + 1).padStart(4, '0')}.xhtml`;
  const perPart = CHAPTERS / PARTS;
  const nav = Array.from({ length: PARTS }, (_, part) => {
    const first = part * perPart;
    const items = chapters
      .slice(first, first + perPart)
      .map((c, i) => `<li><a href="${file(first + i)}">${c.title}</a></li>`);
    return `<li><span epub:type="volume">Volume ${part + 1}: ${NAMES[part]}</span><ol>${items.join('')}</ol></li>`;
  });
  const manifest = chapters.map(
    (_, i) => `<item id="c${i + 1}" href="${file(i)}" media-type="application/xhtml+xml"/>`,
  );
  const spine = chapters.map((_, i) => `<itemref idref="c${i + 1}"/>`);
  return buildZip([
    { name: 'mimetype', data: text('application/epub+zip') },
    {
      name: 'META-INF/container.xml',
      data: text(
        '<?xml version="1.0" encoding="UTF-8"?>\n' +
          '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>' +
          '<rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>' +
          '</rootfiles></container>',
      ),
    },
    {
      name: 'OEBPS/content.opf',
      data: text(
        '<?xml version="1.0" encoding="UTF-8"?>\n' +
          '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">' +
          '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">' +
          `<dc:identifier id="id">quire-bench-large-book-${FIXTURE_VERSION}</dc:identifier>` +
          `<dc:title>${TITLE}</dc:title><dc:creator>Quire Bench</dc:creator><dc:language>en</dc:language>` +
          '</metadata><manifest>' +
          '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>' +
          '<item id="css" href="book.css" media-type="text/css"/>' +
          `${manifest.join('')}</manifest><spine>${spine.join('')}</spine></package>`,
      ),
    },
    {
      name: 'OEBPS/nav.xhtml',
      data: text(
        '<?xml version="1.0" encoding="UTF-8"?>\n' +
          '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">' +
          `<head><title>${TITLE}</title></head><body><nav epub:type="toc"><ol>${nav.join('')}</ol></nav></body></html>`,
      ),
    },
    { name: 'OEBPS/book.css', data: text('p { text-indent: 1.2em; margin: 0; }\nem { font-style: italic; }\n') },
    ...chapters.map((c, i) => ({ name: `OEBPS/${file(i)}`, data: text(c.xhtml) })),
  ]);
}

/** Builds the book once per fixture version; a rename keeps an interrupted write from being reused. */
export function ensureLargeBook() {
  if (!existsSync(LARGE_BOOK_PATH)) {
    mkdirSync(BENCH_DIR, { recursive: true });
    const partial = `${LARGE_BOOK_PATH}.partial`;
    writeFileSync(partial, buildLargeBook());
    renameSync(partial, LARGE_BOOK_PATH);
  }
  return LARGE_BOOK_PATH;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) console.log(ensureLargeBook());
