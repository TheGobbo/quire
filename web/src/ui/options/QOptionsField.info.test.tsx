import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import styles from './options.module.css';
import type { OptionsFieldDef } from './optionsTypes';
import { QOptionsField } from './QOptionsField';

const note: OptionsFieldDef<Record<string, never>> = {
  id: 'note',
  label: 'Print at actual size.',
  control: 'info',
  part: 'registration',
  testId: 'row-note',
};

describe('option-row info notes', () => {
  it('span the whole row as one block of text, with no label column', () => {
    const html = renderToStaticMarkup(<QOptionsField field={note} values={{}} onChange={() => {}} />);
    expect(html).toContain(styles.optRowWide);
    expect(html).toContain(styles.optInfo);
    expect(html).toContain('data-testid="row-note"');
    expect(html).not.toContain(styles.optLabel);
    expect(html.match(/Print at actual size\./g)).toHaveLength(1);
  });
});
