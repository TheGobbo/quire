import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import buttonStyles from '../buttons.module.css';
import type { OptionsFieldDef } from './optionsTypes';
import { QOptionsField } from './QOptionsField';

interface Values {
  running: boolean;
  applying: boolean;
}

const button = (extra: Partial<OptionsFieldDef<Values>> = {}): OptionsFieldDef<Values> => ({
  id: 'suggest',
  label: 'Suggested split',
  control: 'button',
  buttonLabel: 'Suggest',
  testId: 'row-action',
  ...extra,
});

const render = (field: OptionsFieldDef<Values>, values: Values) =>
  renderToStaticMarkup(<QOptionsField field={field} values={values} onChange={() => {}} />);

describe('option-row action buttons', () => {
  it('are sm, the size whose height matches the selects beside them', () => {
    expect(buttonStyles['btn-sm']).toBeTruthy();
    const html = render(button(), { running: false, applying: false });
    expect(html).toContain(buttonStyles['btn-sm']);
    expect(html).not.toContain(buttonStyles['btn-xs']);
  });

  it('pass the row busy and held states to the button', () => {
    const field = button({ buttonBusy: (v) => v.running, buttonHeld: (v) => v.applying });
    const idle = render(field, { running: false, applying: false });
    expect(idle).not.toContain('aria-busy');
    expect(idle).not.toContain('data-q-held');
    expect(render(field, { running: true, applying: false })).toContain('aria-busy="true"');
    expect(render(field, { running: false, applying: true })).toContain('data-q-held=""');
  });
});
