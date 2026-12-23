import { describe, expect, it } from 'vitest';
import { DEFAULT_IMPORT_BOUNDS } from '@/state/store/helpers';
import {
  combineChoicesChanged,
  combineInputFor,
  deriveCombineTitle,
  initialCombineChoices,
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
      {
        ...DEFAULT_IMPORT_BOUNDS,
        max_combine_files: 200,
        max_combine_input_bytes: 256 * 1024 * 1024,
        max_preset_json_bytes: 256 * 1024,
      },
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
      {
        ...DEFAULT_IMPORT_BOUNDS,
        max_combine_files: 2,
        max_combine_input_bytes: 1024 * 1024,
        max_preset_json_bytes: 256 * 1024,
      },
    );
    expect(tooMany.canSubmit).toBe(false);
    expect(tooMany.tooManyFiles).toBe(true);

    const tooBig = validateCombineSelection([fakeFile('big.docx', 2048)], {
      ...DEFAULT_IMPORT_BOUNDS,
      max_combine_files: 10,
      max_combine_input_bytes: 1024,
      max_preset_json_bytes: 256 * 1024,
    });
    expect(tooBig.canSubmit).toBe(false);
    expect(tooBig.tooLargeBytes).toBe(true);
  });

  it('sends Auto by default and the structure policy the user picks', () => {
    const files = [fakeFile('book_one.md'), fakeFile('book_two.md')];
    const initial = initialCombineChoices(files);
    expect(combineInputFor(initial)).toEqual({
      mode: 'auto',
      structure_policy: 'auto',
      title: 'book one',
    });
    expect(
      combineInputFor({ ...initial, structurePolicy: 'h2_chapters', title: '  ' }),
    ).toEqual({ mode: 'auto', structure_policy: 'h2_chapters', title: undefined });
  });

  it('counts a changed structure policy as unsaved, like the other choices', () => {
    const files = [fakeFile('a.md'), fakeFile('b.md')];
    const initial = initialCombineChoices(files);
    expect(combineChoicesChanged(initialCombineChoices(files), initial)).toBe(false);
    expect(combineChoicesChanged({ ...initial, structurePolicy: 'h1_chapters' }, initial)).toBe(
      true,
    );
    expect(combineChoicesChanged({ ...initial, mode: 'flat' }, initial)).toBe(true);
    expect(combineChoicesChanged({ ...initial, title: 'Other' }, initial)).toBe(true);
    expect(combineChoicesChanged({ ...initial, files: [files[1]!, files[0]!] }, initial)).toBe(
      true,
    );
    expect(combineChoicesChanged({ ...initial, files: [files[0]!] }, initial)).toBe(true);
  });
});
