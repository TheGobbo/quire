// Keep the predefined character maps together in one lazy chunk for offline use.
const maps = import.meta.glob<string>('/node_modules/pdfjs-dist/cmaps/*.bcmap', {
  query: '?url&inline',
  import: 'default',
  eager: true,
});

export function getCMap(filename: string): Uint8Array {
  const dataUrl = maps[`/node_modules/pdfjs-dist/cmaps/${filename}`];
  if (!dataUrl) throw new Error(`Unknown PDF character map: ${filename}`);
  return Uint8Array.from(atob(dataUrl.slice(dataUrl.indexOf(',') + 1)), (byte) => byte.charCodeAt(0));
}
