import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { getCMap } from './pdfCMaps';

describe('predefined PDF character maps', () => {
  it('returns the original bytes for every bundled map and rejects unknown names', async () => {
    const dir = join(process.cwd(), 'node_modules/pdfjs-dist/cmaps');
    const files = readdirSync(dir).filter((file) => file.endsWith('.bcmap'));
    expect(files.length).toBeGreaterThan(0);
    for (const file of files) {
      const bytes = await getCMap(file);
      expect(Buffer.from(bytes).equals(readFileSync(join(dir, file))), file).toBe(true);
    }
    await expect(getCMap('../LICENSE')).rejects.toThrow('Unknown PDF character map');
  });
});
