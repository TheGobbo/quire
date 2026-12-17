import { useEffect, useRef, useState } from 'react';
import type {
  ImpositionPatch,
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionSpec,
  ImpositionFormat,
} from '@/client/types';
import { ImposeOptionsDialog } from '@/features/imposeOptions';
import { STEPS } from '@/features/tutorial/steps';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import type { StudioStore } from '@/state/store/types';
import { makeTestVolumeSettings } from '@/state/store/testFixtures';
import { StudioStoreContext } from '@/state/studioStore';
import { QSegmentedControl } from '@/ui';
import { useTopLayer } from '@/ui/topLayer';
import init, { WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { polishAttribute, type PolishTopic } from '../topic';
import './sheet-marks.css';

type Case = 'folio4' | 'quarto2' | 'folio1';

const CASES: Record<Case, { format: ImpositionFormat; sheets: number }> = {
  folio4: { format: 'folio', sheets: 4 },
  quarto2: { format: 'quarto', sheets: 2 },
  folio1: { format: 'folio', sheets: 1 },
};

let engine: Promise<WasmQuireSession> | null = null;

/** The real engine in this frame, for the one call the dialog's figure makes. */
function wasmSession(): Promise<WasmQuireSession> {
  engine ??= init().then(() => new WasmQuireSession());
  return engine;
}

/**
 * The dialog open on Printed marks with fold and collation marks on and sewing marks off, where
 * the owner's report starts. The figure draws from the real engine; settings stay in this frame.
 */
function caseStore(which: Case, session: WasmQuireSession) {
  const { format, sheets } = CASES[which];
  const base = makeTestVolumeSettings();
  const handle = createStudioStore();
  const imposition: ImpositionSpec = {
    ...base.imposition,
    format,
    sheets_per_signature: sheets,
    custom_signatures: null,
    fold_marks: true,
    collation_marks: true,
    sewing_marks: { ...base.imposition.sewing_marks, mode: 'none' },
  };
  const apply = (patch: ImpositionPatch) => {
    const settings = handle.store.getState().volumeSettings!;
    const imp = settings.imposition;
    const sewing_marks = { ...imp.sewing_marks, ...patch.sewing_marks };
    const next = { ...imp, ...patch, sewing_marks } as ImpositionSpec;
    handle.store.setState({ volumeSettings: { ...settings, imposition: next } });
  };
  const client = {
    previewImposition: async (spec: ImpositionSpec, query: ImpositionPreviewQuery) =>
      JSON.parse(
        session.execute_command(
          JSON.stringify({
            preview_imposition: { spec, query: { ...query, logical_pages: query.logical_pages ?? 64 } },
          }),
        ),
      ) as ImpositionPreviewResult,
  };
  handle.store.setState({
    client: client as unknown as StudioStore['client'],
    activeModal: { kind: 'imposeOptions' },
    activeVolumeId: 1,
    // The tutorial's Impose step opens the dialog on Printed marks.
    tutorialStep: STEPS.findIndex((step) => step.id === 'impose'),
    volumeSettings: { ...base, imposition },
    stageImposition: apply,
    updateImposition: async (patch) => {
      apply(patch);
      return true;
    },
  });
  return handle.store;
}

/** The specimen's own case switch. It stays above the open dialog and is no part of the decision. */
function CaseBar({ which, onCase }: { which: Case; onCase: (next: Case) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useTopLayer(ref, true, 1);
  return (
    <div ref={ref} popover="manual" className="shm-bar" data-q-persistent-overlay="">
      <QSegmentedControl<Case>
        ariaLabel="Case"
        value={which}
        onChange={onCase}
        options={[
          { value: 'folio4', label: 'Folio, 4 sheets' },
          { value: 'quarto2', label: 'Quarto, 2 sheets' },
          { value: 'folio1', label: 'Folio, 1 sheet' },
        ]}
      />
    </div>
  );
}

function Specimen({ candidate }: { candidate: string }) {
  // The dialog reads the candidate from <html> as it renders, so set it before the first render.
  if (candidate === 'a') document.documentElement.removeAttribute(polishAttribute(topic.id));
  else document.documentElement.setAttribute(polishAttribute(topic.id), candidate);
  const [which, setWhich] = useState<Case>(() => (sessionStorage.getItem('shm.case') as Case | null) ?? 'folio4');
  const [session, setSession] = useState<WasmQuireSession | null>(null);
  useEffect(() => {
    let live = true;
    void wasmSession().then((s) => live && setSession(s));
    return () => {
      live = false;
    };
  }, []);
  const [store, setStore] = useState<ReturnType<typeof caseStore> | null>(null);
  if (session && !store) setStore(caseStore(which, session));
  if (!store || !session) return null;
  return (
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <ImposeOptionsDialog key={`${candidate}|${which}`} />
      </StudioStoreContext.Provider>
      <CaseBar
        which={which}
        onCase={(next) => {
          sessionStorage.setItem('shm.case', next);
          setWhich(next);
          setStore(caseStore(next, session));
        }}
      />
    </I18nProvider>
  );
}

const topic: PolishTopic = {
  id: 'sheet-marks',
  owner: 'Polish · Last batch',
  title: 'Printed marks: which sheet the preview shows',
  finding:
    'Printed marks shows one sheet. Sewing marks at the centerfold print on the inner sheet, ' +
    'collation and spine ticks on the outer front. The preview moves to the inner sheet only when ' +
    'a sewing setting changes and back when another changes, and nothing lets you choose, so a ' +
    'mark you turned on can be missing from the preview. Try: set Sewing marks to Signature ' +
    'centerfold; hover Collation; toggle Collation off and on; hover Sewing marks; go to Sheet ' +
    'layout. Switch the case at the top (Folio, 1 sheet has no inner sheet). Live app: open the ' +
    'tutorial book, Impose & Sewing Options, Printed marks.',
  layout: 'frames',
  candidates: [
    {
      id: 'a',
      label: 'Now',
      note: 'One sheet, picked by the last setting you changed; only the caption says "Inner sheet".',
    },
    {
      id: 'b',
      label: 'Outer / Inner sheet switch',
      note:
        'A switch beside Back. Pointing at a setting outlines the sheet (and Back) its marks are on; ' +
        'clicking or changing it goes there. Other sections show the outer front.',
    },
  ],
  render: (candidate) => <Specimen candidate={candidate.id} />,
};

export default topic;
