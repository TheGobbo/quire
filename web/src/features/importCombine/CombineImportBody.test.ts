import { describe, expect, it } from 'vitest';
import {
  deriveCombineTitle,
  naturalSortFiles,
  validateCombineSelection,
} from './CombineImportBody';

function fakeFile(name: string, size = 128): File {
  const file = new File(['x'], name);
  Object.defineProperty(file, 'size', { value: size });
  return file;
}

describe('CombineImportBody helpers', () => {
  it('derives clean display titles from filenames', () => {
    expect(deriveCombineTitle('01_first-book.docx')).toBe('01 first book');
    expect(deriveCombineTitle('Part One.md')).toBe('Part One');
    expect(deriveCombineTitle(undefined)).toBe('');
  });

  it('sorts numeric filenames in natural order (1, 2, 10)', () => {
    const input = [fakeFile('ch10.md'), fakeFile('ch2.md'), fakeFile('ch1.md')];
    const sorted = naturalSortFiles(input, 'en');
    expect(sorted.map((f) => f.name)).toEqual(['ch1.md', 'ch2.md', 'ch10.md']);
  });

  it('validates file count, byte budget, and rejects PDF / .quire files', () => {
    const ok = validateCombineSelection(
      [fakeFile('a.docx', 500), fakeFile('b.md', 500)],
      { max_combine_files: 200, max_combine_input_bytes: 256 * 1024 * 1024 },
    );
    expect(ok.canSubmit).toBe(true);
    expect(ok.totalBytes).toBe(1000);

    const withPdf = validateCombineSelection([fakeFile('a.docx'), fakeFile('scan.pdf')]);
    expect(withPdf.canSubmit).toBe(false);
    expect(withPdf.unsupportedFiles.map((f) => f.name)).toEqual(['scan.pdf']);

    const withQuire = validateCombineSelection([fakeFile('a.md'), fakeFile('saved.quire')]);
    expect(withQuire.canSubmit).toBe(false);
    expect(withQuire.unsupportedFiles.map((f) => f.name)).toEqual(['saved.quire']);

    const tooMany = validateCombineSelection(
      [fakeFile('1.md'), fakeFile('2.md'), fakeFile('3.md')],
      { max_combine_files: 2, max_combine_input_bytes: 1024 * 1024 },
    );
    expect(tooMany.canSubmit).toBe(false);
    expect(tooMany.tooManyFiles).toBe(true);

    const tooBig = validateCombineSelection([fakeFile('big.docx', 2048)], {
      max_combine_files: 10,
      max_combine_input_bytes: 1024,
    });
    expect(tooBig.canSubmit).toBe(false);
    expect(tooBig.tooLargeBytes).toBe(true);
  });
});
