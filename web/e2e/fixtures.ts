import { deflateSync } from 'node:zlib';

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

function crc32(buf: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type: string, data: Uint8Array): Buffer {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, 'ascii');
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(crcInput), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

/** Generate a valid RGBA PNG (width x height) with a parchment/crimson geometric motif. */
export function buildSamplePng(width = 64, height = 64): Buffer {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = 1 + width * 4;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    raw[y * stride] = 0; // filter none
    for (let x = 0; x < width; x++) {
      const idx = y * stride + 1 + x * 4;
      const border = x < 4 || y < 4 || x >= width - 4 || y >= height - 4;
      const diag = Math.abs(x - y) < 4 || Math.abs(x + y - width) < 4;
      if (border || diag) {
        raw[idx] = 139;
        raw[idx + 1] = 58;
        raw[idx + 2] = 43;
        raw[idx + 3] = 255;
      } else {
        raw[idx] = 247;
        raw[idx + 1] = 243;
        raw[idx + 2] = 232;
        raw[idx + 3] = 255;
      }
    }
  }
  const idat = deflateSync(raw);
  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

interface ZipEntry {
  name: string;
  data: Uint8Array;
}

/** Minimal store-only ZIP writer (valid for EPUB 3 since `mimetype` is stored first). */
function buildZip(entries: ZipEntry[]): Buffer {
  const localParts: Buffer[] = [];
  const centralParts: Buffer[] = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBuf = Buffer.from(entry.name, 'utf8');
    const dataBuf = Buffer.from(entry.data);
    const crc = crc32(dataBuf);

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed
    local.writeUInt16LE(0, 6); // flags
    local.writeUInt16LE(0, 8); // store
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(dataBuf.length, 18);
    local.writeUInt32LE(dataBuf.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);

    localParts.push(local, nameBuf, dataBuf);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(0, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(dataBuf.length, 20);
    central.writeUInt32LE(dataBuf.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt16LE(0, 30);
    central.writeUInt16LE(0, 32);
    central.writeUInt16LE(0, 34);
    central.writeUInt16LE(0, 36);
    central.writeUInt32LE(0, 38);
    central.writeUInt32LE(offset, 42);

    centralParts.push(central, nameBuf);
    offset += local.length + nameBuf.length + dataBuf.length;
  }

  const centralBuf = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, centralBuf, eocd]);
}

function paragraphBlock(chapterIdx: number, count: number): string {
  const lines: string[] = [];
  for (let i = 0; i < count; i++) {
    lines.push(
      `<p>Chapter ${chapterIdx + 1}, paragraph ${i + 1}: In the quiet bindery beside the river, ` +
        `the craftsperson folded crisp cream cotton sheets into balanced octavo signatures. ` +
        `"Precision," she noted -- "turns ephemeral digital text into a durable codex..." ` +
        `Each needle stitch anchored the kettle thread firmly along the spine so every spread opened flat.</p>`,
    );
  }
  return lines.join('\n');
}

export function buildSampleEpub(opts?: {
  title?: string;
  author?: string;
  rtl?: boolean;
  chapters?: number;
  paragraphsPerChapter?: number;
}): Buffer {
  const title = opts?.title ?? (opts?.rtl ? 'The Right-Bound Codex' : 'The Bindery Chronicles');
  const author = opts?.author ?? 'Clara Vellum';
  const rtl = opts?.rtl ?? false;
  const chapterCount = opts?.chapters ?? 4;
  const paras = opts?.paragraphsPerChapter ?? 18;
  const lang = rtl ? 'ar' : 'en';
  const ppd = rtl ? 'rtl' : 'ltr';

  const png = buildSamplePng(96, 96);

  const manifestItems: string[] = [
    `<item id="plate" href="plate.png" media-type="image/png"/>`,
  ];
  const spineItems: string[] = [];
  const entries: ZipEntry[] = [
    { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii') },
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
    },
    { name: 'OEBPS/plate.png', data: png },
  ];

  for (let i = 0; i < chapterCount; i++) {
    const id = `ch${i + 1}`;
    const href = `chap${i + 1}.xhtml`;
    manifestItems.push(`<item id="${id}" href="${href}" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="${id}"/>`);

    const intro =
      i === 0
        ? `<p>This opening line contains teh deliberate typo and "straight quotes" -- ready for editing...</p>
           <figure><img src="plate.png" alt="Bindery emblem"/><figcaption>Fig. 1: Bindery Crest</figcaption></figure>`
        : '';

    const xhtml = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="${lang}" dir="${ppd}">
<head><title>Chapter ${i + 1}: Folio ${i + 1}</title></head>
<body>
  <h1>Chapter ${i + 1}: Folio ${i + 1}</h1>
  ${intro}
  ${paragraphBlock(i, paras)}
</body>
</html>`;

    entries.push({ name: `OEBPS/${href}`, data: Buffer.from(xhtml, 'utf8') });
  }

  const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:quire-e2e-${rtl ? 'rtl' : 'ltr'}</dc:identifier>
    <dc:title>${title}</dc:title>
    <dc:creator>${author}</dc:creator>
    <dc:language>${lang}</dc:language>
  </metadata>
  <manifest>
    ${manifestItems.join('\n    ')}
  </manifest>
  <spine page-progression-direction="${ppd}">
    ${spineItems.join('\n    ')}
  </spine>
</package>`;

  entries.push({ name: 'OEBPS/content.opf', data: Buffer.from(opf, 'utf8') });
  return buildZip(entries);
}
