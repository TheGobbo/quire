import { useRef, useState } from 'react';
import type { ImpositionFormat, ImpositionSpec, SewingLayout } from '@/client/types';
import { ImposeOptionsDialog } from '@/features/imposeOptions';
import { I18nProvider } from '@/i18n';
import de from '@/i18n/locales/de.json';
import { createStudioStore } from '@/state/store/createStudioStore';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { StudioStoreContext } from '@/state/studioStore';
import { QSegmentedControl } from '@/ui';
import { useTopLayer } from '@/ui/topLayer';
import { polishAttribute, type PolishTopic } from '../topic';
import './signature-labels.css';

type Case = 'one' | 'four' | 'mixed' | 'octavo';
type Lang = 'en' | 'de';

interface CaseSpec {
  format: ImpositionFormat;
  sheets: number[];
  pagesPerSheet: number;
  bifoliaPerSheet: number;
  sewing: SewingLayout | null;
  collation: boolean;
  mode: Pick<ImpositionSpec, 'balance_signatures' | 'uniform_signatures'>;
}

const UNIFORM = { balance_signatures: false, uniform_signatures: true };
const BALANCED = { balance_signatures: true, uniform_signatures: false };

const CASES: Record<Case, CaseSpec> = {
  one: { format: 'folio', sheets: [10], pagesPerSheet: 4, bifoliaPerSheet: 1, sewing: null, collation: false, mode: UNIFORM },
  four: { format: 'folio', sheets: [4, 4, 4, 4], pagesPerSheet: 4, bifoliaPerSheet: 1, sewing: null, collation: false, mode: UNIFORM },
  mixed: {
    format: 'folio',
    sheets: [4, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3],
    pagesPerSheet: 4,
    bifoliaPerSheet: 1,
    sewing: null,
    collation: false,
    mode: BALANCED,
  },
  octavo: {
    format: 'octavo',
    sheets: [2, 2, 2, 2, 2],
    pagesPerSheet: 16,
    bifoliaPerSheet: 4,
    sewing: { spine_height_mm: 148, station_centres_mm: [15, 54.5, 74, 93.5, 133], tape_width_mm: 0 },
    collation: true,
    mode: UNIFORM,
  },
};

/** A studio store with the dialog open and no client: the figure draws from the saved plan alone. */
function caseStore(which: Case) {
  const spec = CASES[which];
  const base = makeTestVolumeSettings();
  const total = spec.sheets.reduce((a, b) => a + b, 0);
  const handle = createStudioStore();
  const imposition: ImpositionSpec = {
    ...base.imposition,
    ...spec.mode,
    format: spec.format,
    sheets_per_signature: Math.max(...spec.sheets),
    collation_marks: spec.collation,
    sewing_marks: {
      mode: spec.sewing ? 'signature_center' : 'none',
      stations: spec.sewing?.station_centres_mm.length ?? 5,
      margin_mm: 15,
      tape_width_mm: 0,
      style: 'ring',
    },
  };
  handle.store.setState({
    activeModal: { kind: 'imposeOptions' },
    activeVolumeId: 1,
    volumeSettings: {
      ...base,
      imposition,
      imposition_summary: {
        ...base.imposition_summary!,
        pages_per_sheet: spec.pagesPerSheet,
        spine_fold_layers: spec.bifoliaPerSheet,
        sewing_layout: spec.sewing,
      },
      compiled_signature_plan: {
        logical_pages: total * spec.pagesPerSheet,
        padded_pages: total * spec.pagesPerSheet,
        blank_pages: 0,
        front_flyleaf_pages: 0,
        back_flyleaf_pages: 0,
        leading_blank_pages: 0,
        trailing_blank_pages: 0,
        sheets_per_sig: spec.sheets,
        minimum_sheets: total,
        total_sheets: total,
        pages_per_sheet: spec.pagesPerSheet,
      },
    },
    updateImposition: async (patch) => {
      const settings = handle.store.getState().volumeSettings!;
      const imp = settings.imposition;
      const sewing_marks = { ...imp.sewing_marks, ...patch.sewing_marks };
      handle.store.setState({ volumeSettings: { ...settings, imposition: { ...imp, ...patch, sewing_marks } as ImpositionSpec } });
      return true;
    },
  });
  return handle.store;
}

function remembered<T extends string>(key: string, fallback: T): T {
  return (sessionStorage.getItem(`sigl.${key}`) as T | null) ?? fallback;
}

/** The specimen's own switches. They stay above the open dialog and are no part of the decision. */
function Switches({ which, lang, onCase, onLang }: {
  which: Case; lang: Lang; onCase: (next: Case) => void; onLang: (next: Lang) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useTopLayer(ref, true, 1);
  return (
    <div ref={ref} popover="manual" className="sigl-bar" data-q-persistent-overlay="">
      <QSegmentedControl<Case>
        ariaLabel="Case"
        value={which}
        onChange={onCase}
        options={[
          { value: 'one', label: '1 sig.' },
          { value: 'four', label: '4 equal' },
          { value: 'mixed', label: '12 mixed' },
          { value: 'octavo', label: 'Octavo, sewn' },
        ]}
      />
      <QSegmentedControl<Lang>
        ariaLabel="Language"
        value={lang}
        onChange={onLang}
        options={[{ value: 'en', label: 'EN' }, { value: 'de', label: 'DE' }]}
      />
    </div>
  );
}

function Specimen({ candidate }: { candidate: string }) {
  // The figure reads the candidate from <html> as it renders. The frame sets that attribute only
  // after its children render, so set it first, or a switch would draw the last candidate.
  if (candidate === 'a') document.documentElement.removeAttribute(polishAttribute(topic.id));
  else document.documentElement.setAttribute(polishAttribute(topic.id), candidate);
  const [which, setWhich] = useState<Case>(() => remembered('case', 'four'));
  const [lang, setLang] = useState<Lang>(() => remembered('lang', 'en'));
  const [store, setStore] = useState(() => caseStore(which));
  return (
    <I18nProvider key={lang} initialLocale={lang} initialMessages={lang === 'en' ? null : de}>
      <StudioStoreContext.Provider value={store}>
        <ImposeOptionsDialog key={`${candidate}|${which}`} />
      </StudioStoreContext.Provider>
      <Switches
        which={which}
        lang={lang}
        onCase={(next) => { sessionStorage.setItem('sigl.case', next); setWhich(next); setStore(caseStore(next)); }}
        onLang={(next) => { sessionStorage.setItem('sigl.lang', next); setLang(next); }}
      />
    </I18nProvider>
  );
}

const topic: PolishTopic = {
  id: 'signature-labels',
  owner: 'Polish · Last batch',
  title: 'Signature diagram text on a phone',
  finding:
    'On a phone the Signatures figure shrinks until its words measure 4 to 6 px. Nobody can read ' +
    'them. Judge on Phone: on wider screens the words already measure about 12 px, so every ' +
    'candidate leaves them as they are. Switch the case and the language at the top of the frame.',
  layout: 'frames',
  screen: 'phone',
  candidates: [
    { id: 'a', label: 'Now', note: 'All words inside the drawing; they shrink with the stage.' },
    {
      id: 'b',
      label: 'One drawing, words under the stage',
      note: 'The drawing is cropped and fills the stage; the words wrap under it, so the stage grows.',
    },
    {
      id: 'c',
      label: 'Two drawings, each with its caption',
      note: 'Each figure gets half the stage and its caption right under it; the stage grows.',
    },
    {
      id: 'd',
      label: 'One drawing, words inside the stage',
      note: 'The stage keeps its height: the words take its lower part and the drawing gets smaller.',
    },
  ],
  render: (candidate) => <Specimen candidate={candidate.id} />,
};

export default topic;
