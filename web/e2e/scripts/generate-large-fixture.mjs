#!/usr/bin/env node
/**
 * Deterministically builds `web/e2e/fixtures/grand-chronicle.epub.zip`:
 * a real novel-scale (~430-page, 36-chapter, 3-plate, boilerplate-inclusive)
 * EPUB 3 stored inside a DEFLATE-9 `.zip` archive so it stays tiny in git
 * (~40-60 KB) while exercising multi-volume auto-splitting, 25+ signatures,
 * long-chapter sliding previews, boilerplate detection, Smart Typography,
 * and Illustrations Studio in Playwright E2E tests.
 */
import { Buffer } from 'node:buffer';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { stdout } from 'node:process';
import { fileURLToPath } from 'node:url';
import { deflateRawSync, deflateSync } from 'node:zlib';

const __dirname = dirname(fileURLToPath(import.meta.url));
const OUT_ZIP = resolve(__dirname, '../fixtures/grand-chronicle.epub.zip');

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  return table;
})();

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, 'ascii');
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function buildPlatePng(width, height, accentRgb) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const stride = 1 + width * 4;
  const raw = Buffer.alloc(stride * height);
  const [ar, ag, ab] = accentRgb;
  for (let y = 0; y < height; y++) {
    raw[y * stride] = 0;
    for (let x = 0; x < width; x++) {
      const idx = y * stride + 1 + x * 4;
      const border = x < 5 || y < 5 || x >= width - 5 || y >= height - 5;
      const innerRule =
        x === 11 || y === 11 || x === width - 12 || y === height - 12;
      const diamond =
        Math.abs(x - width / 2) + Math.abs(y - height / 2) < Math.min(width, height) * 0.24;
      if (border || innerRule || diamond) {
        raw[idx] = ar;
        raw[idx + 1] = ag;
        raw[idx + 2] = ab;
        raw[idx + 3] = 255;
      } else {
        raw[idx] = 247;
        raw[idx + 1] = 242;
        raw[idx + 2] = 231;
        raw[idx + 3] = 255;
      }
    }
  }
  const idat = deflateSync(raw, { level: 9 });
  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

/**
 * Minimal ZIP writer supporting both STORE (0) and DEFLATE (8).
 * Storing entries inside the EPUB and DEFLATE-9 compressing the EPUB inside the
 * outer `.zip` exploits cross-chapter dictionary reuse so a ~1.5 MB book stays
 * around ~25-45 KB in the repository.
 */
function buildZip(entries) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBuf = Buffer.from(entry.name, 'utf8');
    const rawBuf = Buffer.from(entry.data);
    const crc = crc32(rawBuf);
    const method = entry.compress ? 8 : 0;
    const payload = entry.compress ? deflateRawSync(rawBuf, { level: 9 }) : rawBuf;

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(method, 8);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(payload.length, 18);
    local.writeUInt32LE(rawBuf.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    localParts.push(local, nameBuf, payload);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0, 8);
    central.writeUInt16LE(method, 10);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(payload.length, 20);
    central.writeUInt32LE(rawBuf.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt32LE(offset, 42);
    centralParts.push(central, nameBuf);

    offset += local.length + nameBuf.length + payload.length;
  }

  const centralBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...localParts, centralBuf, eocd]);
}

// Varied literary paragraphs (deterministic) so pagination, hyphenation, widow/orphan
// detection, and Smart Typography behave like a real long-form novel.
const SCENES = [
  (ch, p) =>
    `At dawn beside the river mill, Mara measured the grain of the rag paper by touch before laying the ${p}th gathering of Chapter ${ch} along the knocking-down iron. Light filtered through narrow clerestory glass, catching faint lint in the air and warming the brass edge of her bone folder.`,
  (_ch, p) =>
    `"Check the head margin twice," Master Aldous reminded her -- "because an eighth of a millimeter of drift in folio ${p} becomes a crooked gutter by the time the book reaches the sewing frame..." He set a freshly waxed linen skein beside the kettle-stitch guide without looking up from his calipers.`,
  () =>
    `Across the courtyard, apprentices carried wooden drying racks stacked with dampened sheets from the morning pull. Each impression carried the deep bite of metal type, dark charcoal against warm cream cotton, smelling faintly of linseed oil, cedar boards, and rain off the slate eaves.`,
  () =>
    `She counted sixteen pages per octavo signature, checking that odd folios always fell on the recto and that running headers stayed silent on chapter openings. Whenever a lonely final line threatened to spill onto a fresh leaf, she noted its place in graphite along the proof margin.`,
  (ch, p) =>
    `By midday the harbor bells tolled across the lower quarter, and couriers arrived from the university press bearing bundled galleys tied in red tape. Chapter ${ch}, section ${p}, held the chronicle's turning point: a debate over whether lasting editions belonged to gilded vaults or to everyday readers' hands.`,
  () =>
    `"A book that won't lie open on a kitchen table," Mara murmured -- "is merely furniture..." She pared the hinge of a calfskin spine piece until the leather feathered translucently at the bevel, then tested its flex over a hollow-back tube.`,
  () =>
    `Evening settled slowly over the workshop benches. Brass finishing tools cooled on the stove ring while newly pressed volumes rested beneath cast-iron nipping presses, their linen tapes firmly anchored into laced millboard covers that would outlast every passing fashion.`,
  () =>
    `In the ledger at the far end of the counter, every volume recorded its trim size, paper weight, signature count, and spine swell. Numbers alone never made a noble book, yet without honest arithmetic the rounding hammer and backing boards could never coax a stubborn textblock into a graceful swell.`,
];

const SHORT_DIALOGUE = [
  `"Ready?"`,
  `"Almost -- check the outer fold."`,
  `"Clean."`,
  `"Then sew the kettle stitch."`,
];

const CHAPTER_TITLES = [
  'The Guildhall Apprentice',
  'Grain of the Rag Sheet',
  'Calipers and Brass Rules',
  'The First Folding Knife',
  'Ink on Damp Cotton',
  'Kettle Stitch at Dawn',
  'The Harbor Proof Courier',
  'Linen Tapes and Mull',
  'Rounding the Spine',
  'Millboard and Paste',
  'Gilt Edges in Winter',
  'The University Ledger',
  'Quiet Margins',
  'Quarto in the Rain',
  'The Sewing Frame',
  'Headbands of Silk',
  'Marbled Endpapers',
  'The Backing Hammer',
  'Proofs by Candlelight',
  'A Debate of Printers',
  'The Lost Colophon',
  'Paper from the Upper Mill',
  'Copperplate Impressions',
  'The Apprentice Examination',
  'Hollow Back and Hinge',
  'Gold Leaf on Goat',
  'The River Flood',
  'Rescuing the Galleys',
  'Rebinding the Chronicle',
  'Letters from Antwerp',
  'The Brass Typecase',
  'Octavo for Travelers',
  'Evening in the Bindery',
  'The Final Gathering',
  'Pressing Until Morning',
  'The Completed Codex',
];

function wrapXhtml(title, bodyHtml) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en" dir="ltr">
<head><title>${title}</title></head>
<body>
${bodyHtml}
</body>
</html>`;
}

function buildChapterBody(chNum, paraCount, extraIntro = '') {
  const paras = [];
  for (let p = 1; p <= paraCount; p++) {
    if (p % 11 === 0) {
      const line = SHORT_DIALOGUE[(chNum + p) % SHORT_DIALOGUE.length];
      paras.push(`  <p>${line}</p>`);
    } else {
      const sceneFn = SCENES[(chNum * 3 + p) % SCENES.length];
      paras.push(`  <p>${sceneFn(chNum, p)}</p>`);
    }
  }
  return `  <h1>Chapter ${chNum}: ${CHAPTER_TITLES[chNum - 1]}</h1>\n${extraIntro}${paras.join('\n')}`;
}

function buildGrandChronicleEpub() {
  const plate1 = buildPlatePng(120, 90, [139, 58, 43]);
  const plate2 = buildPlatePng(100, 130, [44, 82, 114]);
  const plate3 = buildPlatePng(120, 120, [58, 107, 74]);

  const entries = [
    { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii'), compress: false },
    {
      name: 'META-INF/container.xml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>`,
        'utf8',
      ),
      compress: false,
    },
    { name: 'OEBPS/plate-press.png', data: plate1, compress: false },
    { name: 'OEBPS/plate-binding.png', data: plate2, compress: false },
    { name: 'OEBPS/plate-signatures.png', data: plate3, compress: false },
  ];

  const manifestItems = [
    `<item id="plate-press" href="plate-press.png" media-type="image/png"/>`,
    `<item id="plate-binding" href="plate-binding.png" media-type="image/png"/>`,
    `<item id="plate-signatures" href="plate-signatures.png" media-type="image/png"/>`,
  ];
  const spineItems = [];

  const addSection = (id, href, title, bodyHtml) => {
    manifestItems.push(`<item id="${id}" href="${href}" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="${id}"/>`);
    entries.push({
      name: `OEBPS/${href}`,
      data: Buffer.from(wrapXhtml(title, bodyHtml), 'utf8'),
      compress: false,
    });
  };

  // Front matter boilerplate candidates
  addSection(
    'front-copyright',
    'copyright.xhtml',
    'Copyright',
    `  <h1>Copyright</h1>
  <p>Copyright (c) 2026 Evelyn Parchment. All rights reserved. First craft edition prepared for Quire E2E verification.</p>
  <p>ISBN 978-0-00-000001-0. Printed in octavo signatures on acid-free cotton rag.</p>`,
  );
  addSection(
    'front-authors-note',
    'authors-note.xhtml',
    "Author's Note",
    `  <h1>Author's Note</h1>
  <p>This synthetic long-form chronicle is crafted to exercise every physical bookbinding tool in Quire: multi-volume splits, dozens of signatures, long-chapter sliding previews, boilerplate exclusion, illustrations, and typography polish.</p>`,
  );

  // 36 narrative chapters:
  // - Ch 1 has 80 paragraphs (~15 pages) so sliding-window preview spans 3 full windows (1-6, 7-12, 13-15)
  // - Ch 2..36 have 48 paragraphs (~10-12 pages each) -> ~380-430 total pages (~26+ octavo signatures)
  for (let i = 1; i <= CHAPTER_TITLES.length; i++) {
    let extraIntro = '';
    if (i === 1) {
      extraIntro =
        `  <p>The workshop ledger opened on teh first frost of autumn.</p>\n` +
        `  <p>"Precision matters."</p>\n` +
        `  <figure><img src="plate-press.png" alt="Cast-iron standing press"/><figcaption>Plate I: The Standing Nipping Press</figcaption></figure>\n`;
    } else if (i === 12) {
      extraIntro =
        `  <figure><img src="plate-binding.png" alt="Octavo sewing frame"/><figcaption>Plate II: Linen Tapes on the Sewing Frame</figcaption></figure>\n`;
    } else if (i === 24) {
      extraIntro =
        `  <figure><img src="plate-signatures.png" alt="Folded octavo signatures"/><figcaption>Plate III: Thirty-Two Folded Signatures</figcaption></figure>\n`;
    }
    const paraCount = i === 1 ? 80 : 62;
    addSection(
      `ch${String(i).padStart(2, '0')}`,
      `chap-${String(i).padStart(2, '0')}.xhtml`,
      `Chapter ${i}: ${CHAPTER_TITLES[i - 1]}`,
      buildChapterBody(i, paraCount, extraIntro),
    );
  }

  // Back matter boilerplate candidates
  addSection(
    'back-afterword',
    'afterword.xhtml',
    'Afterword',
    `  <h1>Afterword</h1>
  <p>Thank you for testing Quire with a full-length book. May every signature fold true and every spine open flat.</p>`,
  );
  addSection(
    'back-about-author',
    'about-author.xhtml',
    'About the Author',
    `  <h1>About the Author</h1>
  <p>Evelyn Parchment is a fictional master bookbinder created for Quire's automated craft verification suite.</p>`,
  );

  const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:quire-e2e-grand-chronicle-v1</dc:identifier>
    <dc:title>The Grand Bindery Chronicle</dc:title>
    <dc:creator>Evelyn Parchment</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    ${manifestItems.join('\n    ')}
  </manifest>
  <spine page-progression-direction="ltr">
    ${spineItems.join('\n    ')}
  </spine>
</package>`;

  entries.push({
    name: 'OEBPS/content.opf',
    data: Buffer.from(opf, 'utf8'),
    compress: false,
  });

  return buildZip(entries);
}

const epubBuf = buildGrandChronicleEpub();
const outerZip = buildZip([
  {
    name: 'grand-chronicle.epub',
    data: epubBuf,
    compress: true,
  },
]);

mkdirSync(dirname(OUT_ZIP), { recursive: true });
writeFileSync(OUT_ZIP, outerZip);

stdout.write(
  `Generated ${OUT_ZIP}\n` +
    `  Uncompressed EPUB: ${(epubBuf.length / 1024).toFixed(1)} KiB\n` +
    `  Compressed .zip:   ${(outerZip.length / 1024).toFixed(1)} KiB (${(epubBuf.length / outerZip.length).toFixed(1)}x ratio)\n`,
);
