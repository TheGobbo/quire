import type { PolishTopic } from '../topic';
import './printer-check.css';

/*
 * The candidates live in the real dialog and status bar: `features/panels/printerCheckPolish.ts`
 * reads `data-polish-printer-check`, and ExportPreflightDialog, StatusBar and InspectorBody call
 * it. Until the core has a `printer_checked` flag, a book whose four print offsets are all 0
 * counts as never checked; the tutorial book starts that way.
 */

const STEPS = [
  'Switch to Live app (the board opens there). The tutorial book loads in the frame.',
  'Close or skip the tutorial card if it covers the ribbon.',
  'Impose ribbon: Download, then Imposed PDF (or File, then the sheets PDF).',
  'The print check dialog opens. Compare the Printer row under Fold, the red note (B) and the status bar count.',
  'Check printer opens Impose Options on Center ΔX. Any offset other than 0 turns the row into the calibration summary.',
];

const topic: PolishTopic = {
  id: 'printer-check',
  owner: 'Polish · Print position',
  title: 'Printer check before printing',
  finding:
    'Warn before a print download when the printer was never checked, with a button to the Calibration section, and show one line with the calibration that is set.',
  candidates: [
    { id: 'a', label: 'Now', note: 'The print check dialog as it is' },
    {
      id: 'b',
      label: 'Red, counted',
      note: 'Look: warn-toned note at the top of the dialog, plus the Printer row. Count: +1 in the status bar warnings',
    },
    {
      id: 'c',
      label: 'Calm, counted',
      note: 'Look: the Printer row alone. Count: +1 in the status bar warnings. Every fresh book shows 1 warning while you edit text, and the print dialog says it twice.',
    },
    {
      id: 'd',
      label: 'Calm, note only',
      note: 'Look: same as C. Count: not counted, a note under the Craft Inspector warnings instead. The status bar stays quiet; the print dialog always opens while the printer is unchecked. Recommended by the release thread.',
    },
  ],
  layout: 'frames',
  judgeIn: 'app',
  appPath: '/studio?tutorial=1&runtime=wasm',
  render: (candidate) => (
    <div className="pchk-specimen">
      <h2>Judge this one in Live app</h2>
      <p>
        <strong>{candidate.id.toUpperCase()}: {candidate.label}.</strong> {candidate.note}
      </p>
      <p>
        Two questions. B or C is the look in the dialog: a red note at the top, or the Printer row
        alone. C or D is whether a never-checked printer counts in the status bar warning total.
      </p>
      <p>
        C, counted: every fresh book shows 1 warning while you edit text, and the print dialog says
        it twice. D, note only (recommended by the release thread): the status bar stays quiet; the
        print dialog always opens while the printer is unchecked.
      </p>
      <ol>
        {STEPS.map((step) => <li key={step}>{step}</li>)}
      </ol>
    </div>
  ),
};
export default topic;
