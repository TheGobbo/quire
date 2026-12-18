import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync, inflateRawSync } from 'node:zlib';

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

/** A one-bit scan compresses to a few KB even when its full raster is very large. */
export function buildMonochromePng(width: number, height: number): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 1;
  const raw = Buffer.alloc((1 + Math.ceil(width / 8)) * height);
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(raw)),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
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
export function buildZip(entries: ZipEntry[]): Buffer {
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
  /** Language the OPF and every chapter name (default `en`, or `ar` with `rtl`). */
  lang?: string;
  chapters?: number;
  paragraphsPerChapter?: number;
  includeBoilerplate?: boolean;
  includeSceneBreaks?: boolean;
  /** Extra paragraph at the start of chapter 1, e.g. text with characters no bundled font has. */
  openingParagraph?: string;
  /** Filename for the chapter 1 illustration inside `OEBPS/` (default `plate.png`). */
  imageFilename?: string;
  illustration?: Buffer;
  /** Separate cover artwork declared in the EPUB manifest, outside the reading order. */
  includeCover?: boolean;
}): Buffer {
  const title = opts?.title ?? (opts?.rtl ? 'The Right-Bound Codex' : 'The Bindery Chronicles');
  const author = opts?.author ?? 'Clara Vellum';
  const rtl = opts?.rtl ?? false;
  const chapterCount = opts?.chapters ?? 4;
  const paras = opts?.paragraphsPerChapter ?? 18;
  const lang = opts?.lang ?? (rtl ? 'ar' : 'en');
  const ppd = rtl ? 'rtl' : 'ltr';
  const imageFilename = opts?.imageFilename ?? 'plate.png';

  const png = buildSamplePng(96, 96);

  const manifestItems: string[] = [
    `<item id="plate" href="${imageFilename}" media-type="${imageFilename.endsWith('.svg') ? 'image/svg+xml' : 'image/png'}"/>`,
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
    { name: `OEBPS/${imageFilename}`, data: opts?.illustration ?? png },
  ];

  if (opts?.includeCover) {
    manifestItems.push('<item id="jacket" href="jacket.png" media-type="image/png" properties="cover-image"/>');
    entries.push({ name: 'OEBPS/jacket.png', data: buildSamplePng(360, 460) });
  }

  if (opts?.includeBoilerplate) {
    manifestItems.push(`<item id="toc-html" href="toc.xhtml" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="toc-html"/>`);
    entries.push({
      name: 'OEBPS/toc.xhtml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="${lang}" dir="${ppd}">
<head><title>Table of Contents</title></head>
<body>
  <h1>Table of Contents</h1>
  <p>Chapter 1: Folio 1</p>
  <p>Chapter 2: Folio 2</p>
</body>
</html>`,
        'utf8',
      ),
    });
  }

  for (let i = 0; i < chapterCount; i++) {
    const id = `ch${i + 1}`;
    const href = `chap${i + 1}.xhtml`;
    manifestItems.push(`<item id="${id}" href="${href}" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="${id}"/>`);

    const opening = i === 0 && opts?.openingParagraph ? `<p>${opts.openingParagraph}</p>\n  ` : '';
    const intro =
      i === 0
        ? `<p>This opening line contains teh deliberate typo and "straight quotes" -- ready for editing...</p>
           <figure><img src="${imageFilename}" alt="Bindery emblem"/><figcaption>Fig. 1: Bindery Crest</figcaption></figure>`
        : '';

    const sceneBreakHtml = opts?.includeSceneBreaks && i === 0 ? `<hr/>\n` : '';

    const xhtml = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="${lang}" dir="${ppd}">
<head><title>Chapter ${i + 1}: Folio ${i + 1}</title></head>
<body>
  <h1>Chapter ${i + 1}: Folio ${i + 1}</h1>
  ${opening}${intro}
  ${paragraphBlock(i, Math.min(2, paras))}
  ${sceneBreakHtml}${paras > 2 ? paragraphBlock(i, paras - 2) : ''}
</body>
</html>`;

    entries.push({ name: `OEBPS/${href}`, data: Buffer.from(xhtml, 'utf8') });
  }

  if (opts?.includeBoilerplate) {
    manifestItems.push(`<item id="gutenberg" href="gutenberg.xhtml" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="gutenberg"/>`);
    entries.push({
      name: 'OEBPS/gutenberg.xhtml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="${lang}" dir="${ppd}">
<head><title>Project Gutenberg License</title></head>
<body>
  <h1>Project Gutenberg License</h1>
  <p>This ebook is for the use of anyone anywhere in the United States and most other parts of the world at no cost.</p>
</body>
</html>`,
        'utf8',
      ),
    });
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

/**
 * An EPUB the importer rejects: `not_zip` is plain bytes; `no_container` is a ZIP without
 * `META-INF/container.xml`.
 */
export function buildBrokenEpub(kind: 'not_zip' | 'no_container'): Buffer {
  if (kind === 'not_zip') return Buffer.from('this is not a zip archive', 'utf8');
  return buildZip([
    { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii') },
    { name: 'OEBPS/chap1.xhtml', data: Buffer.from('<html/>', 'utf8') },
  ]);
}

function escapePdfLiteral(text: string): string {
  return text.replace(/\\/g, '\\\\').replace(/\(/g, '\\(').replace(/\)/g, '\\)');
}

type PdfMask = { kind: 'Mask' | 'SMask'; width: number; height: number };
type PdfScan = { width: number; height: number; inline?: boolean; mask?: PdfMask } | 'jpeg2000' | 'group4';

function encodePdfScan(scan: PdfScan) {
  if (typeof scan === 'string') {
    // A solid black 16 × 16 square encoded as JPEG 2000 or CCITT Group 4.
    const square = { width: 16, height: 16, inline: false, mask: undefined };
    return scan === 'jpeg2000'
      ? {
          ...square,
          format: '/BitsPerComponent 8 /Filter /JPXDecode',
          data: Buffer.from(
            'AAAADGpQICANCocKAAAAFGZ0eXBqcDIgAAAAAGpwMiAAAAAtanAyaAAAABZpaGRyAAAAEAAAABAAAQcH' +
            'AAAAAAAPY29scgEAAAAAABEAAABtanAyY/9P/1EAKQAAAAAAEAAAABAAAAAAAAAAAAAAABAAAAAQAAAA' +
            'AAAAAAAAAQcBAf9SAAwAAAABAAQEBAAB/1wAEEBASEhQSEhQSEhQSEhQ/5AACgAAAAAAFgAB/5PfgAgHgICAgP/Z',
            'base64',
          ),
        }
      : {
          ...square,
          format: '/BitsPerComponent 1 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 16 /Rows 16 /BlackIs1 true >>',
          data: Buffer.from('ffff001001', 'hex'),
        };
  }
  return {
    ...scan,
    format: '/BitsPerComponent 8 /Filter /FlateDecode',
    data: deflateSync(Buffer.alloc(scan.width * scan.height, 96)),
  };
}

/** Generate a valid multi-page PDF for E2E PDF-import tests. */
export function buildSamplePdf(opts?: {
  pages?: number;
  widthMm?: number;
  heightMm?: number;
  /** Per-page media boxes, keyed by one-based page number. */
  pageSizesMm?: Record<number, [number, number]>;
  title?: string;
  author?: string;
  rtl?: boolean;
  /** A solid, compressed grayscale image on the first page. */
  scan?: PdfScan;
  /** One printable stamp without an appearance stream on each listed source page. */
  missingStampPages?: number[];
  /** A null array member alongside the original content stream. */
  damagedContentPages?: number[];
  /** A text field whose saved appearance predates the current value. */
  staleFieldPage?: number;
}): Buffer {
  const pageCount = Math.max(1, opts?.pages ?? 16);
  const widthPt = ((opts?.widthMm ?? 148) * 72) / 25.4;
  const heightPt = ((opts?.heightMm ?? 210) * 72) / 25.4;
  const title = opts?.title ?? 'The Typeset Monograph';
  const author = opts?.author ?? 'Aldus Press';
  const rtl = opts?.rtl ?? false;

  // Object numbering:
  // 1: Catalog
  // 2: Pages
  // 3: Helvetica Font
  // 4: Info
  // 5 .. 4 + pageCount: Page objects
  // 5 + pageCount .. 4 + 2*pageCount: Content stream objects
  const scan = opts?.scan && encodePdfScan(opts.scan);
  const scanResource = scan && !scan.inline ? ` /XObject << /Scan ${5 + 2 * pageCount} 0 R >>` : '';
  const scanData = scan?.data;
  const scanOp = scan?.inline && scanData
    ? `BI /W ${scan.width} /H ${scan.height} /BPC 8 /CS /G /F [/AHx /Fl] ID\n${scanData.toString('hex')}>\nEI`
    : '/Scan Do';
  const objects: string[] = [];
  const kidsRefs = Array.from({ length: pageCount }, (_, i) => `${5 + i} 0 R`).join(' ');
  const viewerPrefs = rtl ? ' /ViewerPreferences << /Direction /R2L >>' : '';
  const fieldId = 5 + 2 * pageCount + (scan && !scan.inline ? (scan.mask ? 2 : 1) : 0);
  const form = opts?.staleFieldPage
    ? ` /AcroForm << /Fields [${fieldId} 0 R] /NeedAppearances true /DR << /Font << /F1 3 0 R >> >> /DA (/F1 12 Tf 0 g) >>`
    : '';
  objects.push(`<< /Type /Catalog /Pages 2 0 R${viewerPrefs}${form} >>`);
  objects.push(
    `<< /Type /Pages /Kids [${kidsRefs}] /Count ${pageCount} /MediaBox [0 0 ${widthPt.toFixed(2)} ${heightPt.toFixed(2)}] >>`,
  );
  objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>');
  objects.push(
    `<< /Title (${escapePdfLiteral(title)}) /Author (${escapePdfLiteral(author)}) >>`,
  );

  for (let i = 0; i < pageCount; i++) {
    const contentId = 5 + pageCount + i;
    const contents = opts?.damagedContentPages?.includes(i + 1)
      ? `[${contentId} 0 R null]` : `${contentId} 0 R`;
    const size = opts?.pageSizesMm?.[i + 1];
    const box = size ? ` /MediaBox [0 0 ${size.map((mm) => (mm * 72 / 25.4).toFixed(2)).join(' ')}]` : '';
    const annotations = [];
    if (opts?.missingStampPages?.includes(i + 1)) {
      annotations.push('<< /Type /Annot /Subtype /Stamp /F 4 /Rect [48 72 100 120] >>');
    }
    if (opts?.staleFieldPage === i + 1) annotations.push(`${fieldId} 0 R`);
    const annots = annotations.length ? ` /Annots [${annotations.join(' ')}]` : '';
    objects.push(
      `<< /Type /Page /Parent 2 0 R${box} /Resources << /Font << /F1 3 0 R >>${i === 0 ? scanResource : ''} >> /Contents ${contents}${annots} >>`,
    );
  }
  for (let i = 0; i < pageCount; i++) {
    const pageHeight = opts?.pageSizesMm?.[i + 1]?.[1];
    const labelY = Math.max(48, (pageHeight ? pageHeight * 72 / 25.4 : heightPt) - 96).toFixed(1);
    const paint = scan && i === 0 ? `q 200 0 0 200 48 80 cm ${scanOp} Q\n` : '';
    const stream = `${paint}BT /F1 20 Tf 48 ${labelY} Td (${escapePdfLiteral(title)} - Page ${i + 1}) Tj ET\n`;
    const byteLen = Buffer.byteLength(stream, 'latin1');
    objects.push(`<< /Length ${byteLen} >>\nstream\n${stream}endstream`);
  }
  if (scan && !scan.inline && scanData) {
    const { mask } = scan;
    const maskRef = mask ? `/${mask.kind} ${6 + 2 * pageCount} 0 R ` : '';
    objects.push(
      `<< /Type /XObject /Subtype /Image /Width ${scan.width} /Height ${scan.height} ` +
      `/ColorSpace /DeviceGray ${scan.format} ${maskRef}/Length ${scanData.length} >>\n` +
      `stream\n${scanData.toString('latin1')}\nendstream`,
    );
    if (mask) {
      const soft = mask.kind === 'SMask';
      const rowBytes = soft ? mask.width : Math.ceil(mask.width / 8);
      const data = deflateSync(Buffer.alloc(rowBytes * mask.height, soft ? 255 : 0));
      const format = soft ? '/ColorSpace /DeviceGray /BitsPerComponent 8' : '/ImageMask true /BitsPerComponent 1';
      objects.push(
        `<< /Type /XObject /Subtype /Image /Width ${mask.width} /Height ${mask.height} ` +
        `${format} /Filter /FlateDecode /Length ${data.length} >>\n` +
        `stream\n${data.toString('latin1')}\nendstream`,
      );
    }
  }

  if (opts?.staleFieldPage) {
    const text = 'BT /F1 12 Tf 0 5 Td (DRAFT VALUE) Tj ET\n';
    objects.push(
      `<< /Type /Annot /Subtype /Widget /FT /Tx /T (Version) /V (FINAL VALUE) /Rect [48 140 180 160] /F 4 /AP << /N ${fieldId + 1} 0 R >> >>`,
      `<< /Type /XObject /Subtype /Form /BBox [0 0 132 20] /Resources << /Font << /F1 3 0 R >> >> /Length ${text.length} >>\nstream\n${text}endstream`,
    );
  }
  return assemblePdf(objects);
}

/** Shared red artwork and a green stamp. Blue marks the corner inside the crop. */
export function buildPageTreePdf(): Buffer {
  const stream = (content: string, dict = '') =>
    `<< ${dict} /Length ${content.length} >>\nstream\n${content}endstream`;
  const form = '/Type /XObject /Subtype /Form /BBox [0 0 40 40]';
  const markers = '0 0 1 rg 40 40 40 40 re f\n1 0 1 rg 4 4 10 10 re f\n';
  return assemblePdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 4 /Rotate 270 /Resources << /XObject << /Art 13 0 R >> >> >>',
    '<< /Type /Pages /Parent 2 0 R /Kids [5 0 R 7 0 R 8 0 R 9 0 R] /Count 4 ' +
      '/Rotate 90 /MediaBox [0 0 240 400] /CropBox [0 20 300 380] /Resources << /XObject << /Art 12 0 R /Seal 13 0 R >> >> >>',
    '<< /Title (Page tree) >>',
    '<< /Type /Pages /Parent 3 0 R /Kids [6 0 R] /Count 1 /Rotate null /CropBox 10 0 R /MediaBox null /Resources 10 0 R >>',
    '<< /Type /Page /Parent 5 0 R /Contents 11 0 R /Rotate 10 0 R /CropBox null /MediaBox 10 0 R /Resources null /Annots [14 0 R] >>',
    '<< /Type /Page /Parent 3 0 R /Contents 11 0 R >>',
    '<< /Type /Page /Parent 3 0 R /Contents 16 0 R /Rotate 0 /Resources << >> >>',
    // This page omits /Art from its own resources. The missing name must not leak in from its parent.
    '<< /Type /Page /Parent 3 0 R /Contents 11 0 R /Resources << /ColorSpace << /Gray /DeviceGray >> >> >>',
    'null',
    stream('q 1 0 0 1 110 180 cm /Art Do Q\n' + markers),
    stream('1 0 0 rg 0 0 40 40 re f\n', form + ' /Resources << >>'),
    stream('0 1 0 rg 0 0 40 40 re f\n', form + ' /Resources << >>'),
    '<< /Type /Annot /Subtype /Stamp /F 4 /Rect [180 300 220 340] /AP << /N 15 0 R >> >>',
    stream('/Seal Do\n', form + ' /Resources 10 0 R'),
    stream(markers),
  ]);
}

/** Each compressed stream advances one slot, so replaying it leaves a separate mark. */
export function buildContentReferencesPdf(): Buffer {
  const mark = (color: string) => {
    const data = deflateSync(`${color} rg 24 128 32 32 re f 1 0 0 1 80 0 cm\n`).toString('latin1');
    return `<< /Length ${data.length} /Filter /FlateDecode >>\nstream\n${data}\nendstream`;
  };
  const page = (contents: string) => `<< /Type /Page /Parent 2 0 R /Contents ${contents} >>`;
  return assemblePdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R 5 0 R 6 0 R 7 0 R] /Count 4 /MediaBox [0 0 240 288] /Resources << >> >>',
    page('11 0 R'),
    '<< /Title (Repeated marks) >>',
    page('[8 0 R 9 0 R 8 0 R]'),
    page('[11 0 R 9 0 R 11 0 R]'),
    page('13 0 R'),
    mark('1 0 0'),
    mark('0 0 1'),
    '8 0 R',
    '10 0 R',
    '[9 0 R 11 0 R 10 0 R]',
    '12 0 R',
  ]);
}

/** Three lines of black type with no embedded fonts: Japanese, Symbol and Zapf Dingbats. */
export function buildFontProofPdf(): Buffer {
  const text = Buffer.from('日本語の本と印刷', 'utf16le').swap16().toString('hex');
  const stream = `BT /JP 32 Tf 48 450 Td <${text}> Tj ET
BT /Math 32 Tf 48 300 Td <414247444546> Tj ET
BT /Marks 32 Tf 48 150 Td <2c2d3334> Tj ET
`;
  return assemblePdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 420 595] >>',
    '<< /Type /Page /Parent 2 0 R /Resources << /Font << /JP 5 0 R /Math 8 0 R /Marks 9 0 R >> >> /Contents 10 0 R >>',
    '<< /Title (Font proof) >>',
    '<< /Type /Font /Subtype /Type0 /BaseFont /HeiseiMin-W3-UniJIS-UCS2-H /Encoding /UniJIS-UCS2-H /DescendantFonts [6 0 R] >>',
    '<< /Type /Font /Subtype /CIDFontType0 /BaseFont /HeiseiMin-W3 /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >> /FontDescriptor 7 0 R /DW 1000 >>',
    '<< /Type /FontDescriptor /FontName /HeiseiMin-W3 /Flags 6 /FontBBox [-123 -257 1001 910] /Ascent 723 /Descent -257 /StemV 65 /ItalicAngle 0 /CapHeight 690 >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>',
    `<< /Length ${stream.length} >>\nstream\n${stream}endstream`,
  ]);
}

/** Blue registration patch, green print-only artwork and a red screen-only note. */
export function buildLayeredPdf(): Buffer {
  const page = [
    '0 0 1 rg 50 220 60 60 re f',
    '/OC /Artwork BDC 0 1 0 rg 150 220 60 60 re f EMC',
    '',
  ].join('\n');
  const stamp = '1 0 0 rg 0 0 60 60 re f\n';
  return assemblePdf([
    '<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R] /D << /Order [5 0 R 6 0 R] ' +
      '/AS [<< /Event /View /Category [/View] /OCGs [5 0 R 6 0 R] >> ' +
      '<< /Event /Print /Category [/Print] /OCGs [5 0 R 6 0 R] >>] >> >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 360 504] >>',
    '<< /Type /Page /Parent 2 0 R /Resources << /Properties << /Artwork 5 0 R >> >> /Contents 7 0 R /Annots [8 0 R] >>',
    '<< /Title (Layer proof) >>',
    '<< /Type /OCG /Name (Artwork) /Usage << /View << /ViewState /OFF >> /Print << /PrintState /ON >> >> >>',
    '<< /Type /OCG /Name (Notes) /Usage << /View << /ViewState /ON >> /Print << /PrintState /OFF >> >> >>',
    `<< /Length ${page.length} >>\nstream\n${page}endstream`,
    '<< /Type /Annot /Subtype /Stamp /F 4 /Rect [250 220 310 280] /OC 6 0 R /AP << /N 9 0 R >> >>',
    `<< /Type /XObject /Subtype /Form /BBox [0 0 60 60] /Resources << >> /Length ${stamp.length} >>\nstream\n${stamp}endstream`,
  ]);
}

function assemblePdf(objects: string[]): Buffer {
  const chunks: Buffer[] = [Buffer.from('%PDF-1.5\n%\xE2\xE3\xCF\xD3\n', 'latin1')];
  let offset = chunks[0].length;
  const offsets: number[] = [0]; // obj 0 free entry

  for (let i = 0; i < objects.length; i++) {
    offsets.push(offset);
    const entry = Buffer.from(`${i + 1} 0 obj\n${objects[i]}\nendobj\n`, 'latin1');
    chunks.push(entry);
    offset += entry.length;
  }

  const xrefOffset = offset;
  const xrefLines = [`xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`];
  for (let i = 1; i <= objects.length; i++) {
    xrefLines.push(`${String(offsets[i]).padStart(10, '0')} 00000 n \n`);
  }
  const trailer =
    `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R /Info 4 0 R >>\n` +
    `startxref\n${xrefOffset}\n%%EOF\n`;
  chunks.push(Buffer.from(xrefLines.join('') + trailer, 'latin1'));
  return Buffer.concat(chunks);
}

/**
 * Minimal ZIP reader supporting STORE (0) and DEFLATE (8) entries via the Central Directory.
 * Used both to load `grand-chronicle.epub.zip` and to inspect exported `*-signatures.zip` archives.
 */
export function extractZipEntries(buf: Buffer): Array<{ name: string; data: Buffer }> {
  // Locate End of Central Directory (0x06054b50) scanning backwards from the tail.
  let eocdOffset = -1;
  const minPos = Math.max(0, buf.length - 65557);
  for (let pos = buf.length - 22; pos >= minPos; pos--) {
    if (buf.readUInt32LE(pos) === 0x06054b50) {
      eocdOffset = pos;
      break;
    }
  }
  if (eocdOffset < 0) {
    throw new Error('Not a valid ZIP archive: missing EOCD record');
  }
  const entryCount = buf.readUInt16LE(eocdOffset + 10);
  const cdOffset = buf.readUInt32LE(eocdOffset + 16);

  const out: Array<{ name: string; data: Buffer }> = [];
  let cursor = cdOffset;
  for (let i = 0; i < entryCount; i++) {
    if (buf.readUInt32LE(cursor) !== 0x02014b50) {
      throw new Error(`Invalid ZIP central directory signature at ${cursor}`);
    }
    const method = buf.readUInt16LE(cursor + 10);
    const compressedSize = buf.readUInt32LE(cursor + 20);
    const nameLen = buf.readUInt16LE(cursor + 28);
    const extraLen = buf.readUInt16LE(cursor + 30);
    const commentLen = buf.readUInt16LE(cursor + 32);
    const localHeaderOffset = buf.readUInt32LE(cursor + 42);
    const name = buf.subarray(cursor + 46, cursor + 46 + nameLen).toString('utf8');
    cursor += 46 + nameLen + extraLen + commentLen;

    if (buf.readUInt32LE(localHeaderOffset) !== 0x04034b50) {
      throw new Error(`Invalid ZIP local header signature for ${name}`);
    }
    const localNameLen = buf.readUInt16LE(localHeaderOffset + 26);
    const localExtraLen = buf.readUInt16LE(localHeaderOffset + 28);
    const dataStart = localHeaderOffset + 30 + localNameLen + localExtraLen;
    const raw = buf.subarray(dataStart, dataStart + compressedSize);
    const data = method === 0 ? Buffer.from(raw) : method === 8 ? inflateRawSync(raw) : (() => {
      throw new Error(`Unsupported ZIP compression method ${method} for ${name}`);
    })();
    out.push({ name, data });
  }
  return out;
}

let cachedGrandChronicle: Buffer | null = null;

/**
 * Loads the repository's novel-scale (~400+ page, 36-chapter, 3-plate, boilerplate-inclusive)
 * EPUB from the compressed `web/e2e/fixtures/grand-chronicle.epub.zip` (~15 KiB in git).
 */
export function loadGrandChronicleEpub(): Buffer {
  if (cachedGrandChronicle) return cachedGrandChronicle;
  const fixtureDir = dirname(fileURLToPath(import.meta.url));
  const zipPath = resolve(fixtureDir, 'fixtures/grand-chronicle.epub.zip');
  const entries = extractZipEntries(readFileSync(zipPath));
  const epub = entries.find((e) => e.name.endsWith('.epub'));
  if (!epub) {
    throw new Error(`No .epub entry found inside ${zipPath}`);
  }
  cachedGrandChronicle = epub.data;
  return cachedGrandChronicle;
}

/**
 * Builds an intentionally oversized single-volume EPUB (>500 estimated pages)
 * in memory for red-path compile-limit testing without committing binary bloat.
 */
export function buildOversizeEpub(opts?: {
  title?: string;
  chapters?: number;
  paragraphsPerChapter?: number;
}): Buffer {
  return buildSampleEpub({
    title: opts?.title ?? 'The Endless Folio',
    author: 'Gargantua Press',
    chapters: opts?.chapters ?? 16,
    paragraphsPerChapter: opts?.paragraphsPerChapter ?? 110,
  });
}

/**
 * Builds a compact 10-chapter EPUB whose chapters step across 5..14 paragraphs so multiple
 * chapters land with 1-4 short trailing lines under a new book's default typography while compiling
 * fast.
 */
export function buildShortTrailingEpub(): Buffer {
  const title = 'Short Trailing Study';
  const author = 'Quire Bindery';
  const chapters = 10;
  const manifestItems: string[] = [
    '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>',
  ];
  const spineItems: string[] = [];
  const navLinks: string[] = [];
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
  ];
  for (let i = 0; i < chapters; i++) {
    const id = `ch${i + 1}`;
    const href = `${id}.xhtml`;
    const chTitle = `Chapter ${i + 1}: Page Fit ${i + 5}`;
    manifestItems.push(`<item id="${id}" href="${href}" media-type="application/xhtml+xml"/>`);
    spineItems.push(`<itemref idref="${id}"/>`);
    navLinks.push(`<li><a href="${href}">${chTitle}</a></li>`);
    entries.push({
      name: `OEBPS/${href}`,
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en">
  <head><title>${chTitle}</title></head>
  <body>
    <h1>${chTitle}</h1>
    ${paragraphBlock(i, i + 5)}
  </body>
</html>`,
        'utf8',
      ),
    });
  }
  entries.push({
    name: 'OEBPS/nav.xhtml',
    data: Buffer.from(
      `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
  <head><title>Contents</title></head>
  <body><nav epub:type="toc"><ol>${navLinks.join('')}</ol></nav></body>
</html>`,
      'utf8',
    ),
  });
  entries.push({
    name: 'OEBPS/content.opf',
    data: Buffer.from(
      `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:short-trailing-study</dc:identifier>
    <dc:title>${title}</dc:title>
    <dc:creator>${author}</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>${manifestItems.join('')}</manifest>
  <spine>${spineItems.join('')}</spine>
</package>`,
      'utf8',
    ),
  });
  return buildZip(entries);
}

/**
 * Builds a valid standalone TTF derived from a bundled Liberation Serif face with its family
 * name patched in-place to a distinct 16-ASCII-character family (default `"Quire Test Serif"`),
 * so dual-runtime E2E tests can upload a font under an unrelated filename (e.g. `mystery-font.ttf`)
 * and verify core-parsed family detection offline.
 */
export function buildRenamedTestFontTtf(
  familyName = 'Quire Test Serif',
  face: 'Regular' | 'Italic' = 'Regular',
): Buffer {
  const from = 'Liberation Serif';
  if (familyName.length !== from.length || /[^\x20-\x7e]/.test(familyName)) {
    throw new Error(`familyName must be exactly ${from.length} printable ASCII characters`);
  }
  const fixtureDir = dirname(fileURLToPath(import.meta.url));
  const buf = Buffer.from(
    readFileSync(resolve(fixtureDir, `../public/fonts/LiberationSerif-${face}.ttf`)),
  );
  const fromAscii = Buffer.from(from, 'ascii');
  const toAscii = Buffer.from(familyName, 'ascii');
  for (let pos = buf.indexOf(fromAscii); pos !== -1; pos = buf.indexOf(fromAscii, pos + toAscii.length)) {
    toAscii.copy(buf, pos);
  }
  const fromU16 = Buffer.from(from, 'utf16le').swap16();
  const toU16 = Buffer.from(familyName, 'utf16le').swap16();
  for (let pos = buf.indexOf(fromU16); pos !== -1; pos = buf.indexOf(fromU16, pos + toU16.length)) {
    toU16.copy(buf, pos);
  }
  return buf;
}

/**
 * Builds a Google-Fonts-style `.zip` containing static `.ttf` files under `static/`,
 * license metadata, and macOS `__MACOSX/` clutter for dual-runtime font archive tests.
 */
export function buildSampleFontZip(prefix = 'BundleSerif'): Buffer {
  const fixtureDir = dirname(fileURLToPath(import.meta.url));
  const regular = readFileSync(resolve(fixtureDir, '../public/fonts/LiberationSerif-Regular.ttf'));
  const italic = readFileSync(resolve(fixtureDir, '../public/fonts/LiberationSerif-Italic.ttf'));
  return buildZip([
    { name: 'OFL.txt', data: Buffer.from('SIL Open Font License\n', 'utf8') },
    { name: 'README.txt', data: Buffer.from('Font bundle\n', 'utf8') },
    { name: '__MACOSX/._junk.ttf', data: Buffer.from('not a font', 'utf8') },
    { name: `static/${prefix}-Regular.ttf`, data: regular },
    { name: `static/${prefix}-Italic.ttf`, data: italic },
  ]);
}

/**
 * Builds an EPUB exercising inline formatting (bold, italic, sup, sub, br, footnote, ruby),
 * CSS + inline block alignments (center, right, blockquote attribution, aligned subheading),
 * lists, and Calibre-style dominant `.calibre1 { text-align: left }` body boilerplate.
 */
export function buildFormattedInlineEpub(): Buffer {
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
    {
      name: 'OEBPS/styles.css',
      data: Buffer.from(
        `.calibre1 { text-align: left; }
.centered { text-align: center; }
.sig { text-align: right; }
`,
        'utf8',
      ),
    },
    {
      name: 'OEBPS/ch1.xhtml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en">
  <head>
    <title>Chapter 1: Typesetter Proof</title>
    <link rel="stylesheet" type="text/css" href="styles.css"/>
  </head>
  <body>
    <h1>Chapter 1: Typesetter Proof</h1>
    <p class="calibre1">The <em>linen thread</em> binds <strong>every folio</strong> cleanly, even on the 1<sup>st</sup> pass with H<sub>2</sub>O sizing.<a href="#fn1" epub:type="noteref">1</a></p>
    <p class="calibre1">Line one.<br/>Line two with <ruby>漢字<rt>かんじ</rt></ruby> gloss.</p>
    <p class="centered">Dedicated to the Bindery</p>
    <p class="sig">Signed, Master Binder</p>
    <blockquote>
      <p>Truth endures in <em>good paper</em>.</p>
      <p style="text-align: right">The Guild</p>
    </blockquote>
    <h2 style="text-align: center">Part II: Notes</h2>
    <ul>
      <li>First <strong>checked</strong> leaf</li>
      <li>Second <em>folded</em> sheet</li>
    </ul>
    <p class="calibre1">Third body paragraph kept on the default book alignment.</p>
    <p class="calibre1">Fourth body paragraph confirming dominant left-class suppression.</p>
    <p class="calibre1">Fifth body paragraph for realistic chapter rhythm.</p>
    <p class="calibre1">Sixth body paragraph closing the proof chapter.</p>
    <aside id="fn1" epub:type="footnote"><p>Sized with wheat paste.</p></aside>
  </body>
</html>`,
        'utf8',
      ),
    },
    {
      name: 'OEBPS/nav.xhtml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
  <head><title>Contents</title></head>
  <body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Chapter 1: Typesetter Proof</a></li></ol></nav></body>
</html>`,
        'utf8',
      ),
    },
    {
      name: 'OEBPS/content.opf',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:formatted-inline-proof</dc:identifier>
    <dc:title>Typesetter Proof</dc:title>
    <dc:creator>Quire Press</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="css" href="styles.css" media-type="text/css"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>`,
        'utf8',
      ),
    },
  ];
  return buildZip(entries);
}

/**
 * Assemble the checked-in Proof Book fixture (`web/e2e/fixtures/proof-book/`) into an in-memory
 * EPUB 3 archive with `mimetype` stored first.
 */
export function buildProofBookEpub(): Buffer {
  const here = dirname(fileURLToPath(import.meta.url));
  const root = resolve(here, 'fixtures/proof-book');
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir).sort()) {
      const full = resolve(dir, name);
      if (statSync(full).isDirectory()) {
        walk(full);
      } else {
        files.push(full);
      }
    }
  };
  walk(root);
  const rels = files
    .map((full) => ({
      name: relative(root, full).split('\\').join('/'),
      full,
    }))
    .sort((a, b) => {
      if (a.name === 'mimetype') return -1;
      if (b.name === 'mimetype') return 1;
      return a.name.localeCompare(b.name);
    });
  return buildZip(
    rels.map((entry) => ({
      name: entry.name,
      data: readFileSync(entry.full),
    })),
  );
}

/**
 * An EPUB shaped like `pandoc --toc` output: the navigation document sits first in the spine and
 * holds the `toc` and `landmarks` navs. Importing it records only informational notes (the
 * navigation lists left out and the structure summary), never a warning.
 */
export function buildPandocNavEpub(): Buffer {
  const xhtml = (title: string, body: string) =>
    Buffer.from(
      `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en">
<head><title>${title}</title></head>
<body>${body}</body>
</html>`,
      'utf8',
    );
  const chapters = [1, 2, 3].map((n) => ({
    href: `ch00${n}.xhtml`,
    title: `Chapter ${n}`,
    body: `<section id="chapter-${n}" class="level1"><h1>Chapter ${n}</h1>\n${Array.from(
      { length: 8 },
      (_, i) =>
        `<p>Paragraph ${i + 1} of chapter ${n}. The binder folds each sheet in half, then in half ` +
        `again, and gathers the folded sheets into a signature ready for sewing along the spine.</p>`,
    ).join('\n')}</section>`,
  }));
  const tocList = chapters
    .map((c) => `<li><a href="${c.href}#chapter-${c.title.slice(-1)}">${c.title}</a></li>`)
    .join('');
  const nav = `<nav epub:type="toc" id="toc"><h1 id="toc-title">Contents</h1><ol class="toc">${tocList}</ol></nav>
<nav epub:type="landmarks" id="landmarks" hidden="hidden"><ol><li><a href="${chapters[0].href}" epub:type="bodymatter">Start</a></li></ol></nav>`;
  const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:quire-e2e-pandoc-nav</dc:identifier>
    <dc:title>Pandoc Folio</dc:title>
    <dc:creator>Clara Vellum</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    ${chapters.map((c, i) => `<item id="ch${i + 1}" href="${c.href}" media-type="application/xhtml+xml"/>`).join('\n    ')}
  </manifest>
  <spine>
    <itemref idref="nav"/>
    ${chapters.map((_, i) => `<itemref idref="ch${i + 1}"/>`).join('\n    ')}
  </spine>
</package>`;
  return buildZip([
    { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii') },
    {
      name: 'META-INF/container.xml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="EPUB/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>`,
        'utf8',
      ),
    },
    { name: 'EPUB/content.opf', data: Buffer.from(opf, 'utf8') },
    { name: 'EPUB/nav.xhtml', data: xhtml('Pandoc Folio', nav) },
    ...chapters.map((c) => ({ name: `EPUB/${c.href}`, data: xhtml(c.title, c.body) })),
  ]);
}

/**
 * A Markdown manuscript with one fenced code listing (indentation, a blank line, and runs of
 * spaces inside lines) and one verse paragraph whose lines end in hard line breaks.
 */
export const PREFORMATTED_MARKDOWN = [
  '# Code and Verse',
  '',
  '## Chapter 1: The Listing',
  '',
  'The bindery keeps its folding routine as a short program.',
  '',
  '```python',
  'def fold(sheets):',
  '    for sheet in sheets:',
  '        crease(sheet,  2)',
  '',
  '    return  sheets',
  '```',
  '',
  'Full fathom five thy father lies;\\',
  'Of his bones are coral made;\\',
  'Those are pearls that were his eyes.',
  '',
  'Then the sewing begins along the spine.',
].join('\n');
