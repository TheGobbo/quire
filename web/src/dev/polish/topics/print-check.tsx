import { useRef, useState, type ReactNode } from 'react';
import { createStore } from 'zustand/vanilla';
import { formatStructuredWarningAtPage } from '@/client/humanizeError';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import type { StructuredWarning } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { ExportPreflightDialog } from '@/features/panels/ExportPreflightDialog';
import { preflightSources, printPreflight } from '@/features/panels/printPreflight';
import { printSize } from '@/features/printSummary';
import { I18nProvider, useI18n } from '@/i18n';
import ptBR from '@/i18n/locales/pt-BR.json';
import type { StudioStore } from '@/state/store/types';
import { StudioStoreContext, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QSegmentedControl } from '@/ui';
import { useTopLayer } from '@/ui/topLayer';
import type { PolishTopic } from '../topic';
import './print-check.css';

type Book = 'notes' | 'clean' | 'fronts' | 'blocked';
type Lang = 'en' | 'pt-BR';

const COPY = {
  en: {
    title: 'Check before you print',
    titleShort: 'Check your print choices',
    file: 'Print Sheets PDF, 8 sheets',
    choices: 'Your print choices',
    change: 'Change',
    sides: 'Sides',
    both: 'Both sides, flip on short edge',
    fronts: 'Fronts only',
    paper: 'Paper',
    fold: 'Fold',
    folio: 'Folio (2 pages per side)',
    frontsNote: 'This file has one side of each sheet. Download the backs separately.',
    quiet: 'Use the same sides and paper in your printer, at actual size (100%). Print one sheet first to check.',
    inspector: 'Craft Inspector still shows',
    blockedHead: 'Fix this first',
    images: (n: number) => (n === 1 ? 'image that may print blurry' : 'images that may print blurry'),
    short: (n: number) => (n === 1 ? 'chapter that ends with only a few lines' : 'chapters that end with only a few lines'),
    lone: (n: number) => (n === 1 ? 'line left alone at a page break' : 'lines left alone at a page break'),
    open: 'Open Craft Inspector',
    download: 'Download',
  },
  'pt-BR': {
    title: 'Confira antes de imprimir',
    titleShort: 'Confira suas escolhas de impressão',
    file: 'PDF de folhas, 8 folhas',
    choices: 'Suas escolhas de impressão',
    change: 'Alterar',
    sides: 'Lados',
    both: 'Frente e verso, virar pela borda curta',
    fronts: 'Só frentes',
    paper: 'Papel',
    fold: 'Dobra',
    folio: 'Fólio (2 páginas por lado)',
    frontsNote: 'Este arquivo tem um lado de cada folha. Baixe os versos separadamente.',
    quiet: 'Use os mesmos lados e papel na impressora, em tamanho real (100%). Imprima uma folha antes para conferir.',
    inspector: 'O Inspetor de Acabamento ainda mostra',
    blockedHead: 'Corrija isto primeiro',
    images: (n: number) => (n === 1 ? 'imagem que pode sair borrada' : 'imagens que podem sair borradas'),
    short: (n: number) => (n === 1 ? 'capítulo que termina com poucas linhas' : 'capítulos que terminam com poucas linhas'),
    lone: (n: number) => (n === 1 ? 'linha sozinha na quebra de página' : 'linhas sozinhas na quebra de página'),
    open: 'Abrir o Inspetor de Acabamento',
    download: 'Baixar',
  },
};

/** Only the state both dialogs read. The specimen never compiles a book. */
function bookStore(book: Book) {
  const findings = book === 'notes' || book === 'blocked';
  const warnings: StructuredWarning[] = book === 'blocked' ? [{
    code: 'text_outside_trim',
    message: 'Text crosses the trim edge.',
    page: 3,
    detail: { kind: 'text_outside_trim', sample: 'For everyone who read the first drafts', signatures: [1] },
  } as StructuredWarning] : [];
  const image = (i: number) => ({
    asset_id: `images/plate-${i}.jpg`, export_name: `plate-${i}.jpg`, severity: 'low',
    effective_dpi: 180 + i, role: 'illustration', placement: 'block',
  });
  return createStore(() => ({
    exportPreflight: { kind: 'imposed' },
    structure: { title: 'The Long Voyage', volumes: [{ volume_id: 1, node_ids: [] }], excluded: [], nodes: [] },
    activeVolumeId: 1,
    selectedNodeId: null,
    isPdfProject: false,
    images: [],
    textDrafts: {},
    imposedOutput: null,
    reimposeOwed: false,
    impositionPending: false,
    diagnostics: {
      total_pages: 32,
      warnings: warnings.map((w) => w.message),
      structured_warnings: warnings,
      image_warnings: findings ? [1, 2, 3, 4].map(image) : [],
      short_trailing_pages: findings ? [{ title: 'The Harbour', page: 14, trailing_lines: 2 }] : [],
      widows_and_orphans: findings
        ? [{ kind: 'orphan', page: 9 }, { kind: 'widow', page: 21 }, { kind: 'widow', page: 27 }] : [],
      signature_plan: { total_sheets: 8, sheets_per_sig: [4, 4] },
    },
    volumeSettings: {
      volume_id: 1,
      layout: { trim_width_mm: 148, trim_height_mm: 210 },
      imposition: {
        sheet_width_mm: 297, sheet_height_mm: 210, format: 'folio', flip_edge: 'short_edge',
        duplex_mode: book === 'fronts' ? 'fronts_only' : 'duplex',
      },
    },
    confirmExportPreflight: () => Promise.resolve(),
    cancelExportPreflight: () => {},
    setSignaturesDialogOpen: () => {},
    openInspector: () => {},
  }) as unknown as StudioStore);
}

const noop = () => {};

function PrintCheck({ short }: { short: boolean }) {
  const i18n = useI18n();
  const { t, locale } = i18n;
  const c = COPY[locale as Lang] ?? COPY.en;
  const sources = useStudioShallow((s) => ({ ...preflightSources(s), exportPreflight: s.exportPreflight! }));
  const { shortItems, widowItems, imageItems, engineWarnings, blocked, count } = printPreflight(
    sources.exportPreflight, sources, i18n,
  );
  const imp = sources.volumeSettings!.imposition;
  const fronts = imp.duplex_mode === 'fronts_only';
  const preset = SHEET_PRESETS.find((p) => p.id === matchedSheetPresetId(imp));
  const side = t(imp.sheet_width_mm > imp.sheet_height_mm ? 'impose.orientationLandscape' : 'impose.orientationPortrait');
  const size = printSize(i18n, imp);
  const problems = engineWarnings.map((w) => formatStructuredWarningAtPage(w, i18n));
  // Each kind of finding with its count in a warning chip, as the Craft Inspector counts it.
  const gist = ([
    [imageItems.length, c.images],
    [shortItems.length, c.short],
    [widowItems.length, c.lone],
  ] as const).filter(([n]) => n > 0);
  const list = (heading: string, lines: ReactNode[]) => (
    <section className="ppc-section">
      <div className="ppc-head"><h3>{heading}</h3></div>
      <ul className="ppc-gist">{lines.map((line, i) => <li key={i}>{line}</li>)}</ul>
    </section>
  );
  const counted = (
    <section className="ppc-section">
      <div className="ppc-head"><h3>{c.inspector}</h3></div>
      <ul className="ppc-counts">
        {gist.map(([n, text]) => (
          <li key={text(n)}><QBadge tone="warn">{i18n.formatNumber(n, 0)}</QBadge><span>{text(n)}</span></li>
        ))}
      </ul>
    </section>
  );
  const change = <QButton variant="secondary" size="xs" onClick={noop}>{c.change}</QButton>;
  return (
    <QDialog
      open
      onOpenChange={noop}
      title={blocked ? t('preflight.titleClipped') : short ? c.titleShort : c.title}
      description={c.file}
      size="md"
      bodyLayout="document"
      confirm
      footer={
        <>
          {count > 0 && (
            <QButton variant={blocked ? 'primary' : 'secondary'} size="sm" onClick={noop}>{c.open}</QButton>
          )}
          {!blocked && <QButton variant="primary" size="sm" onClick={noop}>{c.download}</QButton>}
        </>
      }
    >
      <div className="ppc-body">
        {blocked && list(c.blockedHead, problems)}
        {fronts && (
          <p role="note" className={`ppc-strong ${studioStyles.optHint} ${studioStyles.optHintWarn}`}>{c.frontsNote}</p>
        )}
        {!blocked && (
          <section className="ppc-section">
            {!short && <div className="ppc-head"><h3>{c.choices}</h3>{change}</div>}
            <dl className="ppc-rows">
              <dt>{c.sides}</dt><dd>{fronts ? c.fronts : c.both}</dd>
              <dt>{c.paper}</dt><dd>{preset ? `${preset.name} ${side.toLowerCase()} (${size})` : size}</dd>
              <dt>{c.fold}</dt><dd>{c.folio}</dd>
            </dl>
            {short && <div>{change}</div>}
            <p className="ppc-quiet">{c.quiet}</p>
          </section>
        )}
        {gist.length > 0 && counted}
      </div>
    </QDialog>
  );
}

function remembered<T extends string>(key: string, fallback: T): T {
  return (sessionStorage.getItem(`ppc.${key}`) as T | null) ?? fallback;
}

/** The specimen's own switches. They stay above the open dialog and are no part of the decision. */
function Switches({ book, lang, onBook, onLang }: {
  book: Book; lang: Lang; onBook: (book: Book) => void; onLang: (lang: Lang) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useTopLayer(ref, true, 1);
  return (
    <div ref={ref} popover="manual" className="ppc-bar" data-q-persistent-overlay="">
      <QSegmentedControl<Book>
        ariaLabel="Book"
        value={book}
        onChange={onBook}
        options={[
          { value: 'notes', label: 'Usual book' },
          { value: 'clean', label: 'Clean book' },
          { value: 'fronts', label: 'Fronts only' },
          { value: 'blocked', label: 'Blocked' },
        ]}
      />
      <QSegmentedControl<Lang>
        ariaLabel="Language"
        value={lang}
        onChange={onLang}
        options={[{ value: 'en', label: 'English' }, { value: 'pt-BR', label: 'Português' }]}
      />
    </div>
  );
}

function Specimen({ candidate }: { candidate: string }) {
  const [book, setBook] = useState<Book>(() => remembered('book', 'notes'));
  const [lang, setLang] = useState<Lang>(() => remembered('lang', 'en'));
  const [store, setStore] = useState(() => bookStore(book));
  const now = book === 'clean' || book === 'fronts'
    ? <p className="ppc-none">No check today: the file downloads at once.</p>
    : <ExportPreflightDialog />;
  return (
    <I18nProvider key={lang} initialLocale={lang} initialMessages={lang === 'en' ? null : ptBR}>
      <StudioStoreContext.Provider value={store}>
        {candidate === 'a' ? now : <PrintCheck short={candidate === 'c'} />}
      </StudioStoreContext.Provider>
      <Switches
        book={book}
        lang={lang}
        onBook={(next) => { sessionStorage.setItem('ppc.book', next); setBook(next); setStore(bookStore(next)); }}
        onLang={(next) => { sessionStorage.setItem('ppc.lang', next); setLang(next); }}
      />
    </I18nProvider>
  );
}

const topic: PolishTopic = {
  id: 'print-check',
  owner: 'Polish · Last batch',
  title: 'Check before you print',
  finding:
    'The check before a download is scattered and hard to read. It should be crystal clear about the ' +
    'choices that can waste paper. Switch the book and the language at the top of the frame.',
  layout: 'frames',
  inApp: false,
  candidates: [
    { id: 'a', label: 'Now', note: 'Opens only when the Craft Inspector has something to show.' },
    { id: 'b', label: 'The list', note: 'The title says when, the heading says what. Change sits beside the heading.' },
    { id: 'c', label: 'The list, one title', note: 'The title names the choices, so there is no second heading. Change sits under the rows.' },
  ],
  render: (candidate) => <Specimen candidate={candidate.id} />,
};

export default topic;
