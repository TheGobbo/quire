#!/usr/bin/env node
// Builds the tutorial sample book "Pip the Bindery Mouse" as an EPUB 3 file at
// public/samples/pip-the-bindery-mouse.epub. The output is byte-for-byte
// deterministic: fixed ZIP timestamps, fixed entry order, no random values.
//
// The text has two deliberate features that the Quire tutorial relies on:
// straight ASCII quotes and apostrophes throughout (for the smart-quote step),
// and exactly one typo in the first paragraph of Chapter One (for the
// find-and-fix step). The PNG plate is low resolution on purpose so that the
// image inspector flags its print DPI. Keep these features when you edit the text.
import fs from 'node:fs';
import path from 'node:path';
import { Buffer } from 'node:buffer';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(__dirname, '..');
const outFile = path.join(webDir, 'public', 'samples', 'pip-the-bindery-mouse.epub');

// ---------------------------------------------------------------------------
// CRC32, PNG and store-only ZIP writer (same shape as e2e/fixtures.ts)
// ---------------------------------------------------------------------------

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

function encodePng(width, height, rgba) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const stride = 1 + width * 4;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    raw[y * stride] = 0; // filter: none
    rgba.copy(raw, y * stride + 1, y * width * 4, (y + 1) * width * 4);
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', deflateSync(raw, { level: 9 })),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

// Fixed DOS timestamp for every entry: 2026-11-25 12:00:00.
const DOS_TIME = 12 << 11;
const DOS_DATE = ((2026 - 1980) << 9) | (11 << 5) | 25;

function buildZip(entries) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBuf = Buffer.from(entry.name, 'utf8');
    const dataBuf = Buffer.from(entry.data);
    const crc = crc32(dataBuf);

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed
    local.writeUInt16LE(0, 6); // flags
    local.writeUInt16LE(0, 8); // method: store
    local.writeUInt16LE(DOS_TIME, 10);
    local.writeUInt16LE(DOS_DATE, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(dataBuf.length, 18);
    local.writeUInt32LE(dataBuf.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    localParts.push(local, nameBuf, dataBuf);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4); // version made by
    central.writeUInt16LE(20, 6); // version needed
    central.writeUInt16LE(0, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(DOS_TIME, 12);
    central.writeUInt16LE(DOS_DATE, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(dataBuf.length, 20);
    central.writeUInt32LE(dataBuf.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt32LE(offset, 42);
    centralParts.push(central, nameBuf);

    offset += local.length + nameBuf.length + dataBuf.length;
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

// ---------------------------------------------------------------------------
// Illustrations
// ---------------------------------------------------------------------------

// Chapter One plate: Pip beside a stack of folded signatures and an open book.
const PIP_SVG = `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300" width="400" height="300">
<rect width="400" height="300" fill="#f5ecd7"/>
<rect y="236" width="400" height="64" fill="#a8784f"/>
<rect y="236" width="400" height="6" fill="#7a5233"/>
<g stroke="#7a5233" stroke-width="2">
<rect x="196" y="206" width="156" height="30" rx="3" fill="#fbf6ea"/>
<rect x="202" y="182" width="146" height="26" rx="3" fill="#f2e8d2"/>
<rect x="198" y="160" width="150" height="24" rx="3" fill="#fbf6ea"/>
</g>
<g stroke="#e0d3b8" stroke-width="1.5">
<line x1="204" y1="221" x2="344" y2="221"/>
<line x1="210" y1="195" x2="340" y2="195"/>
<line x1="206" y1="172" x2="340" y2="172"/>
</g>
<path d="M188 160 L272 146 L356 160 L356 166 L272 152 L188 166 Z" fill="#8b3a2b"/>
<path d="M196 158 Q234 136 272 148 L272 152 Q234 142 196 162 Z" fill="#fbf6ea" stroke="#7a5233" stroke-width="1.5"/>
<path d="M348 158 Q310 136 272 148 L272 152 Q310 142 348 162 Z" fill="#fbf6ea" stroke="#7a5233" stroke-width="1.5"/>
<g stroke="#c9b48f" stroke-width="1.2">
<line x1="210" y1="152" x2="258" y2="144"/>
<line x1="286" y1="144" x2="334" y2="152"/>
</g>
<rect x="150" y="150" width="8" height="88" rx="4" fill="#efe4c9" stroke="#a8784f" stroke-width="1.5" transform="rotate(14 154 194)"/>
<path d="M64 224 C24 230 18 262 50 268 C82 274 112 262 140 270" fill="none" stroke="#c98f8a" stroke-width="4" stroke-linecap="round"/>
<ellipse cx="102" cy="198" rx="40" ry="38" fill="#8a7560"/>
<ellipse cx="106" cy="206" rx="22" ry="24" fill="#b3a08a"/>
<ellipse cx="84" cy="236" rx="12" ry="5" fill="#e3a3a0"/>
<ellipse cx="122" cy="236" rx="12" ry="5" fill="#e3a3a0"/>
<ellipse cx="136" cy="196" rx="9" ry="6" fill="#e3a3a0" transform="rotate(-30 136 196)"/>
<circle cx="88" cy="116" r="22" fill="#8a7560"/>
<circle cx="88" cy="116" r="14" fill="#e8a7a4"/>
<circle cx="146" cy="116" r="22" fill="#8a7560"/>
<circle cx="146" cy="116" r="14" fill="#e8a7a4"/>
<ellipse cx="118" cy="148" rx="34" ry="30" fill="#8a7560"/>
<path d="M140 140 Q162 152 160 162 Q146 168 132 164 Z" fill="#8a7560"/>
<circle cx="160" cy="161" r="5" fill="#d9817c"/>
<circle cx="128" cy="144" r="5" fill="#3b2a20"/>
<circle cx="130" cy="142" r="1.6" fill="#fbf6ea"/>
<circle cx="104" cy="144" r="5" fill="#3b2a20"/>
<circle cx="106" cy="142" r="1.6" fill="#fbf6ea"/>
<g stroke="#5c4a3c" stroke-width="1.2" stroke-linecap="round">
<line x1="150" y1="160" x2="176" y2="154"/>
<line x1="150" y1="163" x2="178" y2="164"/>
<line x1="150" y1="166" x2="174" y2="174"/>
</g>
<path d="M112 160 Q118 166 124 160" fill="none" stroke="#3b2a20" stroke-width="1.5" stroke-linecap="round"/>
</svg>
`;

// Chapter Three plate: a spool of linen thread with a needle. Drawn small on
// purpose (96 x 72 px), so the print-DPI check in the image inspector fires.
function drawThreadPng() {
  const w = 96;
  const h = 72;
  const px = Buffer.alloc(w * h * 4);
  const set = (x, y, [r, g, b]) => {
    if (x < 0 || y < 0 || x >= w || y >= h) return;
    const i = (y * w + x) * 4;
    px[i] = r;
    px[i + 1] = g;
    px[i + 2] = b;
    px[i + 3] = 255;
  };
  const fillRect = (x0, y0, x1, y1, c) => {
    for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) set(x, y, c);
  };
  const fillEllipse = (cx, cy, rx, ry, c) => {
    for (let y = Math.floor(cy - ry); y <= Math.ceil(cy + ry); y++) {
      for (let x = Math.floor(cx - rx); x <= Math.ceil(cx + rx); x++) {
        const dx = (x - cx) / rx;
        const dy = (y - cy) / ry;
        if (dx * dx + dy * dy <= 1) set(x, y, c);
      }
    }
  };
  const line = (x0, y0, x1, y1, c, thick = 0) => {
    const steps = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0)) * 2;
    for (let s = 0; s <= steps; s++) {
      const x = Math.round(x0 + ((x1 - x0) * s) / steps);
      const y = Math.round(y0 + ((y1 - y0) * s) / steps);
      fillRect(x - thick, y - thick, x + thick, y + thick, c);
    }
  };

  const cream = [245, 236, 215];
  const woodDark = [122, 82, 51];
  const wood = [168, 120, 79];
  const linen = [222, 210, 180];
  const linenShade = [196, 180, 145];
  const oxblood = [139, 58, 43];
  const steel = [120, 124, 130];
  const steelLight = [190, 194, 200];

  fillRect(0, 0, w - 1, h - 1, cream);
  fillRect(0, 60, w - 1, h - 1, [232, 218, 188]);
  // Spool: thread core between two wooden flanges.
  fillRect(22, 18, 50, 56, linen);
  for (let y = 20; y <= 54; y += 3) line(22, y, 50, y + 1, linenShade);
  fillEllipse(36, 16, 20, 5, wood);
  fillEllipse(36, 15, 20, 4, [190, 142, 98]);
  fillEllipse(36, 15, 4, 1.5, woodDark);
  fillEllipse(36, 58, 20, 5, woodDark);
  fillRect(16, 55, 56, 58, wood);
  // Loose thread from the spool to the needle eye.
  line(50, 30, 60, 26, linenShade);
  line(60, 26, 70, 30, linenShade);
  line(70, 30, 78, 22, linenShade);
  // Needle lying diagonally, with an eye near the top.
  line(58, 58, 84, 16, steel, 1);
  line(59, 56, 83, 18, steelLight);
  fillRect(80, 20, 81, 23, cream);
  // A small oxblood pincushion dot beside the spool, for colour.
  fillEllipse(72, 56, 7, 4, oxblood);
  fillEllipse(70, 54, 2, 1, [176, 96, 80]);
  return encodePng(w, h, px);
}

// ---------------------------------------------------------------------------
// Book text
// ---------------------------------------------------------------------------

const TITLE = 'Pip the Bindery Mouse';
const CREATOR = 'The Quire Workshop';
const IDENTIFIER = 'urn:uuid:5f1c2e7a-3b9d-4c8e-a6f0-2d7b9e41c3a5';
const MODIFIED = '2026-11-25T00:00:00Z';
const RIGHTS =
  'An original work written for the Quire tutorial. Dedicated to the public domain under CC0 1.0 Universal.';

const FIGURE_PIP = {
  figure: true,
  src: 'images/pip-and-the-signatures.svg',
  alt: 'A small grey-brown mouse with pink ears and a long tail stands beside a stack of folded paper with an open book on top.',
  caption: 'Pip beside three freshly folded signatures, with the bone folder close at hand.',
};

const FIGURE_THREAD = {
  figure: true,
  src: 'images/linen-thread.png',
  alt: 'A wooden spool of pale linen thread with a steel needle lying beside it.',
  caption: "The spool of linen thread and the needle that sewed Pip's first book.",
};

const CHAPTERS = [
  {
    title: 'Chapter One: The Paper Mountain',
    blocks: [
      'At the end of a crooked lane, in an old bindery that smelled of wheat paste and leather and teh dust of a hundred winters, there lived a small mouse named Pip. Pip had grey-brown fur, pink ears that turned toward every sound, and a long tail that was always getting caught in things. Home was a snug hollow behind the bottom drawer of the type cabinet, lined with soft scraps of blotting paper.',
      'Every day, Pip watched Mr. Abernathy, the binder, at his long oak bench. He folded and pressed and stitched, and by evening there were new books standing in a row on the shelf. Every night, when the lamps were out and the door was locked, Pip climbed onto the bench to look at what he had made.',
      'One night, Pip found something new. In the corner of the bench stood a great white heap of paper offcuts, taller than Pip, taller even than the glue pot. "It\'s a mountain," Pip whispered. "A paper mountain."',
      '"It\'s the scrap pile," said a creaky voice. "But I suppose a mountain is a fine name for it." Out from behind the glue pot came Old Tansy, the oldest mouse in the bindery. Her whiskers were white, and she wore a thimble on her head when it rained, because the roof had a leak.',
      '"What does he do with all of it?" Pip asked.',
      '"Some of it lights the stove," said Tansy. "But some of it is good enough for a small book. A mouse-sized book." "Would you like to learn how one is made?"',
      'Pip\'s ears stood straight up. "I\'d like that more than cheese," Pip said, and meant it.',
      'Tansy pulled a single sheet from the pile and smoothed it flat. "First, we look at the grain," she said. "Paper is made of tiny fibres that mostly lie the same way, like grass after the wind. That direction is the grain. Fold along the grain and the paper bends politely. Fold against it and the paper fights you, and the fold cracks."',
      '"How can you tell which way it goes?" asked Pip.',
      '"Bend it gently, without creasing," said Tansy. "One way feels soft and easy. The other way pushes back. Try it."',
      'Pip tried it. It was true. One way the paper curled like a sleepy cat. The other way it sprang back stiffly. "This way," Pip said, pointing. "It\'s softer this way."',
      '"Good. Your fold should follow that soft bend, so the grain runs up and down the spine of your book. Then the pages will turn easily and lie down quietly."',
      'Tansy dragged over a smooth, flat stick, pale and polished, almost as long as Pip\'s tail. "This is a bone folder," she said. "Mr. Abernathy dropped it behind the bench years ago and never found it. We use it to make a crease sharp and neat."',
      'Pip lined up the corners very carefully and pressed the fold with the bone folder, sliding it from the middle toward each edge. The crease came out crisp and straight.',
      '"There," said Tansy. "A sheet folded once in half is called a folio. It has two leaves, and each leaf has two sides, so one folio gives you four pages."',
      '"Four pages from one sheet!" said Pip. "That\'s clever."',
      '"It gets better," said Tansy. "Fold three more folios just the same way."',
      'Pip did. Then Tansy showed Pip how to tuck the folios inside one another, like nesting bowls, so the folds lined up in one neat edge. "When folios are nested like this, they make a signature," she said. "A book is built from signatures, one after another, the way a wall is built from bricks."',
      'Pip counted on tiny fingers. "Four folios, four pages each. That\'s sixteen pages in one signature."',
      '"That\'s right. And how many signatures would you like in your book?"',
      'Pip looked at the paper mountain, which was very large, and then at the stove, which was very hungry. "Three," Pip decided. "Three is a good number for a first book."',
      'So they folded until the moon had moved from one window to the next. When they were finished, three plump signatures sat on the bench, pressed flat under the heavy brass weight Mr. Abernathy used to keep his papers still.',
      FIGURE_PIP,
      '"Tomorrow night," said Tansy, yawning, "we sew."',
      'Pip curled up behind the drawer, far too excited to sleep. Somewhere above, the signatures waited under their weight, holding their folds like a secret.',
    ],
  },
  {
    title: 'Chapter Two: Needle and Thread',
    blocks: [
      'The next night it was raining, so Old Tansy arrived with her thimble on her head. She carried a needle nearly as tall as she was, and a little coil of pale thread.',
      '"This is linen thread," she said, laying it on the bench. "Linen comes from the flax plant. It\'s strong, it doesn\'t stretch, and it will hold a book together long after you and I are only a story."',
      '"Is it very old?" asked Pip.',
      '"This piece? No, Mr. Abernathy dropped it this morning. But linen has been sewing books for centuries."',
      'Tansy pulled the thread across a lump of beeswax three times. "Waxing keeps it from tangling and helps it grip," she said. "Now we need holes."',
      'Tansy opened the first signature to the very middle, where the innermost fold lay like a valley. "This fold will become the spine of your book," she said. "The spine is the backbone. Everything hangs from it."',
      'She showed Pip how to make a paper guide, a narrow strip marked with five evenly spaced dots. Pip laid the guide in the valley of the fold and, with the point of the needle, pricked a hole at each dot, right through all four folios at once. It took a lot of pushing. Pip\'s ears went pink to the very tips.',
      '"Do the same for the other two," Tansy said, "with the same guide. If the holes don\'t line up, the book will be crooked, and a crooked book always looks a little sorry for itself."',
      'Then Tansy threaded the needle and tied a small knot at the end. "Now," she said, "we go in and out, in and out, along the fold."',
      'Pip pushed the needle in through the first hole from the outside, out again through the second, and back in through the third. The thread followed along the inside of the fold like a pale little road. At the last hole, Pip came out on the outside of the spine and stopped.',
      '"What now?" said Pip. "There\'s nowhere left to go."',
      '"Now you climb," said Tansy. She set the second signature on top of the first, with its holes lined up exactly. "Go in through the end hole of this one and sew back the other way."',
      'Pip sewed back along the second signature, in and out, and the thread drew the two signatures snugly together. When the needle came out at the far end, near the knot, Tansy held up one paw.',
      '"Here is the most important stitch of all," she said. "It\'s called the kettle stitch. Slip the needle down between the first and second signatures, behind the thread that\'s already there. Then bring it up through the loop you\'ve made, and pull it gently."',
      'Pip did it slowly, with the tip of a pink tongue poking out. The thread caught itself in a small, tidy knot at the very end of the spine.',
      '"That little knot locks one signature to the one below," said Tansy. "Without it, the signatures would slide about like loose pancakes. With it, they hold hands. You\'ll make one at each end, every time you climb."',
      '"Why is it called a kettle stitch?" asked Pip.',
      'Tansy\'s whiskers twitched. "Some say it looks like a little chain. Some say it\'s because binders are always stopping to put the kettle on. I\'m not sure anyone remembers. Keep going."',
      'Pip added the third signature, sewed across it, made another kettle stitch at the end, and then one more for good luck, which Tansy said was perfectly allowed. Then Pip snipped the thread with Tansy\'s scissors, which were really a broken pair of nail clippers, and set the bundle down.',
      'It wasn\'t a book yet. It was a stack of folded paper with thread along its back, a little lumpy at the spine. But when Pip lifted it, nothing fell out. The signatures stayed together, held by rows of stitches and two rows of tiny knots.',
      '"It\'s holding," Pip said in wonder. "It\'s really holding."',
      '"Of course it is," said Tansy. "You sewed it."',
      'A drop fell from the leak in the roof and landed, plink, in Tansy\'s thimble. She tipped the water out and put it back on.',
      '"Tomorrow," she said, "we give it a cover, and then we see if it opens flat."',
      '"What happens if it doesn\'t?" asked Pip.',
      '"Then we learn why," said Tansy, "and we make another one. That\'s how every binder begins."',
    ],
  },
  {
    title: 'Chapter Three: A Book That Opens Flat',
    blocks: [
      'On the third night the sky was clear and full of stars, and the bindery was bright with moonlight. Pip was waiting on the bench long before Tansy arrived, holding the sewn signatures carefully in both paws.',
      '"First, endpapers," said Tansy, climbing up with a scrap of paper the colour of old wine. "Mr. Abernathy uses this to line his finest covers. There was a corner left over."',
      'She showed Pip how to fold two pieces of the dark red paper into folios, one for the front and one for the back. "Endpapers are the doors of a book," she said. "They join the pages to the cover, and they\'re the first thing a reader sees. A good door makes you want to come inside."',
      'Pip brushed a thin line of paste along the edge of each endpaper and pressed one to the front signature and one to the back. "Thin," Tansy reminded. "Paste is like jam. Too much, and everything sticks to everything."',
      'Next came the spine. Tansy had Pip stand the sewn book on its bottom edge and brush a little glue across the back, working it between the signatures with the tip of the brush. Then they laid a strip of soft cloth over the glue, wider than the spine, so that it hung over each side like little wings.',
      '"That\'s the mull," said Tansy. "It gives the spine a coat to wear, and something for the cover to hold on to."',
      'While the glue dried, they made the cover. Pip cut two small boards from the back of an old notepad, each a whisker bigger than the pages, and a narrow strip for the spine. Tansy found a piece of oxblood paper, deep red and a little speckled, and they glued the boards onto it with a small gap beside each one.',
      '"Why the gaps?" asked Pip.',
      '"Those are the hinges," said Tansy. "If the boards were pressed tight together, the cover couldn\'t bend. The gap lets it swing open like a garden gate."',
      'They folded the edges of the red paper over the boards and smoothed them down with the bone folder. Then, very carefully, Pip set the book inside the cover, pasted the outer leaf of each endpaper, and closed the cover over it, front and back.',
      '"Now it rests," said Tansy, and they put the whole thing under the brass weight. "A new book needs to sit still for a while, like a loaf of bread before you slice it."',
      'They waited. Tansy told Pip about the first book she had ever made, which had come out upside down and backwards. Pip laughed so hard that one pink ear turned inside out.',
      'At last, Tansy lifted the weight. There it was: a tiny book, no bigger than a postage stamp, with a deep red cover and a straight, tidy spine.',
      'Pip opened it. The cover swung on its hinges. The dark red endpaper unfolded like a curtain. Pip turned to the very middle of a signature, where the stitches showed along the fold, and let go.',
      'The book stayed open. It didn\'t snap shut. It didn\'t lift its pages like a startled bird. It simply lay there, flat on the bench, both pages open to the moonlight.',
      '"It opens flat," Pip breathed.',
      '"Because you folded with the grain," said Tansy, "and sewed through the fold, and kept the glue thin. A book that opens flat is a book that wants to be read."',
      FIGURE_THREAD,
      'Pip ran a paw across the empty pages. "What should I put in it?"',
      '"That\'s the best part," said Tansy. "It\'s your book. You decide."',
      'So Pip found the stub of a pencil, hardly longer than a grain of rice, and on the first page wrote, in careful small letters: This book was made by Pip, with help from Old Tansy, in the bindery at the end of the crooked lane.',
      'On the next page, Pip began to write the story of the paper mountain.',
      'In the morning, Mr. Abernathy noticed that his old bone folder had reappeared beside the glue pot, and that a tiny red book was tucked behind the type cabinet, where something small had clearly been sleeping. He looked at it for a long time. Then he put it back exactly where he had found it, and he smiled, and he didn\'t say a word.',
      { colophon: "Pip the Bindery Mouse is an original story written for the Quire tutorial. It is dedicated to the public domain under CC0 1.0, so you're free to print it, bind it, and share it." },
    ],
  },
];

// ---------------------------------------------------------------------------
// EPUB package
// ---------------------------------------------------------------------------

function esc(s) {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

function escAttr(s) {
  return esc(s).replace(/"/g, '&quot;');
}

function renderBlock(block) {
  if (typeof block === 'string') return `<p>${esc(block)}</p>`;
  if (block.figure) {
    return [
      '<figure>',
      `  <img src="${escAttr(block.src)}" alt="${escAttr(block.alt)}"/>`,
      `  <figcaption>${esc(block.caption)}</figcaption>`,
      '</figure>',
    ].join('\n');
  }
  if (block.colophon) return `<p class="colophon"><small>${esc(block.colophon)}</small></p>`;
  throw new Error('unknown block');
}

function chapterXhtml(chapter) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en" dir="ltr">
<head>
<meta charset="UTF-8"/>
<title>${esc(chapter.title)}</title>
</head>
<body>
<section epub:type="chapter">
<h1>${esc(chapter.title)}</h1>
${chapter.blocks.map(renderBlock).join('\n')}
</section>
</body>
</html>
`;
}

function chapterHref(i) {
  return `chapter-${i + 1}.xhtml`;
}

function navXhtml() {
  const items = CHAPTERS.map(
    (c, i) => `<li><a href="${chapterHref(i)}">${esc(c.title)}</a></li>`,
  ).join('\n');
  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en" lang="en">
<head>
<meta charset="UTF-8"/>
<title>${esc(TITLE)}</title>
</head>
<body>
<nav epub:type="toc" id="toc">
<h1>Contents</h1>
<ol>
${items}
</ol>
</nav>
</body>
</html>
`;
}

function contentOpf() {
  const chapterItems = CHAPTERS.map(
    (_, i) =>
      `<item id="ch${i + 1}" href="${chapterHref(i)}" media-type="application/xhtml+xml"/>`,
  );
  const spineItems = CHAPTERS.map((_, i) => `<itemref idref="ch${i + 1}"/>`);
  return `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid" xml:lang="en">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">${IDENTIFIER}</dc:identifier>
    <dc:title>${esc(TITLE)}</dc:title>
    <dc:creator>${esc(CREATOR)}</dc:creator>
    <dc:language>en</dc:language>
    <dc:rights>${esc(RIGHTS)}</dc:rights>
    <meta property="dcterms:modified">${MODIFIED}</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    ${chapterItems.join('\n    ')}
    <item id="fig-pip" href="${FIGURE_PIP.src}" media-type="image/svg+xml"/>
    <item id="fig-thread" href="${FIGURE_THREAD.src}" media-type="image/png"/>
  </manifest>
  <spine page-progression-direction="ltr">
    ${spineItems.join('\n    ')}
  </spine>
</package>
`;
}

const CONTAINER_XML = `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
`;

const utf8 = (s) => Buffer.from(s, 'utf8');

const entries = [
  { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii') },
  { name: 'META-INF/container.xml', data: utf8(CONTAINER_XML) },
  { name: 'OEBPS/content.opf', data: utf8(contentOpf()) },
  { name: 'OEBPS/nav.xhtml', data: utf8(navXhtml()) },
  ...CHAPTERS.map((c, i) => ({ name: `OEBPS/${chapterHref(i)}`, data: utf8(chapterXhtml(c)) })),
  { name: `OEBPS/${FIGURE_PIP.src}`, data: utf8(PIP_SVG) },
  { name: `OEBPS/${FIGURE_THREAD.src}`, data: drawThreadPng() },
];

const epub = buildZip(entries);
fs.mkdirSync(path.dirname(outFile), { recursive: true });
fs.writeFileSync(outFile, epub);
console.log(`[samples] Wrote ${path.relative(webDir, outFile)} (${epub.length} bytes)`);
