// Group the lazy map modules at build time to keep offline warming bounded.
const maps = import.meta.glob<string>('/node_modules/pdfjs-dist/cmaps/*.bcmap', {
  query: '?url&inline',
  import: 'default',
});

export async function getCMap(filename: string): Promise<Uint8Array> {
  const load = maps[`/node_modules/pdfjs-dist/cmaps/${filename}`];
  if (!load) throw new Error(`Unknown PDF character map: ${filename}`);
  const dataUrl = await load();
  return Uint8Array.from(atob(dataUrl.slice(dataUrl.indexOf(',') + 1)), (byte) => byte.charCodeAt(0));
}
