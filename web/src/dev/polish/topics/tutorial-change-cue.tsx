import { useState, type CSSProperties, type ReactNode } from 'react';
import { QButton, QSegmentedControl } from '@/ui';
import { Info, RotateCcw, X } from '@/ui/icons';
import type { PolishCandidate, PolishTopic } from '../topic';
import './tutorial-change-cue.css';

/**
 * Four tutorial moments, each right after the learner's change, drawn as the workspace shows them:
 * paper on the canvas, the changed spot, and the guide's card below. The pages are diagrams
 * (bars for lines). Candidate `a` is the app today; `b`, `c` and `d` put one shared cue on the
 * changed spot. Replay shows the cue arriving again.
 */

type Kind = 'now' | 'b' | 'c' | 'd';

/** A box on a page, in percent of the page. */
interface Box {
  l: number;
  t: number;
  w: number;
  h: number;
}

/** Where a note sits next to its mark. */
type Place = 'outside-left' | 'outside-right' | 'below' | 'above';

interface CueSpec {
  /** `here`: the thing is now here. `gone`: the thing was here and left. */
  mode: 'here' | 'gone';
  box: Box;
  note: string;
  tip: string;
  place: Place;
  /** Smart Typography only: the note holds the Before / After switch. */
  compare?: true;
}

/* ---------- Paper, drawn as a diagram ---------- */

/** One text line per entry: its width in percent; 0 ends a paragraph with a gap-free indent next. */
function Lines({ from, count, last, indentFirst = false }: {
  from: number;
  count: number;
  /** Width of the last line, in percent, when it is a paragraph's short last line. */
  last?: number;
  indentFirst?: boolean;
}) {
  return (
    <div className="tccLines" style={{ top: `${from}%` }}>
      {Array.from({ length: count }, (_, i) => (
        <span
          key={i}
          className="tccLine"
          data-indent={indentFirst && i === 0 ? '' : undefined}
          style={{ width: `${i === count - 1 && last !== undefined ? last : 100}%` }}
        />
      ))}
    </div>
  );
}

function Page({ side, folio, children, caption }: {
  side: 'left' | 'right' | 'solo';
  folio?: string;
  children?: ReactNode;
  caption?: string;
}) {
  return (
    <div className="tccPage" data-side={side}>
      <div className="tccText">{children}</div>
      {caption && <span className="tccCaption">{caption}</span>}
      {folio && <span className="tccFolio" data-side={side}>{folio}</span>}
    </div>
  );
}

/* ---------- The cue candidates ---------- */

function Mark({ kind, spec, onDismiss, before, setBefore }: {
  kind: Kind;
  spec: CueSpec;
  onDismiss: () => void;
  before: boolean;
  setBefore: (b: boolean) => void;
}) {
  const { box } = spec;
  const style: CSSProperties = { left: `${box.l}%`, top: `${box.t}%`, width: `${box.w}%`, height: `${box.h}%` };
  return (
    <div className="tccMark" data-mode={spec.mode} data-kind={kind} data-compare={spec.compare ? '' : undefined} style={style}>
      {kind === 'c' && <span className="tccDim" aria-hidden="true" />}
      {kind !== 'c' && (
        <div className="tccNote" data-place={spec.place} role="status">
          <span className="tccNoteText">{spec.note}</span>
          {spec.compare && (
            <QSegmentedControl<'before' | 'after'>
              value={before ? 'before' : 'after'}
              onChange={(v) => setBefore(v === 'before')}
              ariaLabel="Compare"
              options={[
                { value: 'before', label: 'Before' },
                { value: 'after', label: 'After' },
              ]}
            />
          )}
          <span className="tccNoteTools">
            <button type="button" className="tccIcon" data-q-tip={spec.tip} aria-label={spec.tip}>
              <Info />
            </button>
            <button type="button" className="tccIcon" aria-label="Hide this mark" data-q-tip="Hide this mark" onClick={onDismiss}>
              <X />
            </button>
          </span>
        </div>
      )}
    </div>
  );
}

/* ---------- The four moments ---------- */

interface Moment {
  id: string;
  title: string;
  /** What the guide says now, after the change. */
  guide: string;
  /** What the guide adds in candidate `c`, where the words live in the guide. */
  cues: readonly CueSpec[];
  pill: string;
  render: (marks: ReactNode[], before: boolean, marked: boolean) => ReactNode;
}

const QUOTE_BEFORE = '"We have not cared to live in the place ourselves," said Lord Canterville, "since my grandaunt, the Dowager Duchess of Bolton, was frightened into a fit…';
const QUOTE_AFTER = '“We have not cared to live in the place ourselves,” said Lord Canterville, “since my grandaunt, the Dowager Duchess of Bolton, was frightened into a fit…';

function Quoted({ text, before, marked }: { text: string; before: boolean; marked: boolean }) {
  return (
    <>
      {text.split(/(["“”])/u).map((part, i) =>
        marked && /["“”]/u.test(part)
          ? <mark key={i} className="tccGlyph" data-before={before ? '' : undefined}>{part}</mark>
          : part,
      )}
    </>
  );
}

const MOMENTS: readonly Moment[] = [
  {
    id: 'quotes',
    title: '3 · Fix the quotes, right after Apply',
    guide: 'The passage now uses typographic quotes.',
    pill: 'Text · Chapter I',
    cues: [{
      mode: 'here',
      box: { l: -2, t: -6, w: 104, h: 104 },
      note: 'Curly quotes now.',
      tip: 'Smart Typography changed the straight quotes (" ") to curly ones (“ ”), as printed books set them. Switch Before and After to compare.',
      place: 'below',
      compare: true,
    }],
    render: (marks, before, marked) => (
      <div className="tccTextView">
        <p className="tccProse tccFaded">When Mr. Hiram B. Otis, the American Minister, bought Canterville Chase, every one told him he was doing a very foolish thing…</p>
        <div className="tccProseWrap">
          <p className="tccProse tccLast"><Quoted text={before ? QUOTE_BEFORE : QUOTE_AFTER} before={before} marked={marked} /></p>
          {marks}
        </div>
      </div>
    ),
  },
  {
    id: 'typeset',
    title: '4 · Number the pages, right after Typeset',
    guide: 'The numbers now sit at the outer corners of the pages.',
    pill: 'Pages 2–3 of 32',
    cues: [{
      mode: 'here',
      box: { l: 80, t: 90, w: 14, h: 7 },
      note: 'Page number, now here.',
      tip: 'Bottom outer puts the number in the outside bottom corner of each page. The title page and blank pages stay without one.',
      place: 'outside-right',
    }],
    render: (marks) => (
      <div className="tccSpread">
        <Page side="left" caption="Blank verso" />
        <Page side="right" folio="3">
          <span className="tccHeading" />
          <Lines from={22} count={9} last={60} indentFirst />
          <Lines from={50} count={10} last={45} indentFirst />
          {marks}
        </Page>
      </div>
    ),
  },
  {
    id: 'inspect',
    title: '5 · Check page breaks, right after the guard',
    guide: 'Pages 26 and 27: each line now stays with its paragraph.',
    pill: 'Pages 26–27 of 32',
    cues: [
      {
        mode: 'gone',
        box: { l: 8, t: 6, w: 84, h: 4 },
        note: 'This line was alone at the top of the page. Now it’s with its paragraph.',
        tip: 'A line left alone at the top of a page is called a widow. The guard keeps it with the rest of its paragraph.',
        place: 'outside-left',
      },
      {
        mode: 'gone',
        box: { l: 8, t: 87, w: 84, h: 4 },
        note: 'This line was alone at the bottom. Now it’s with its paragraph.',
        tip: 'A paragraph’s first line left alone at the bottom of a page is called an orphan. The guard moves it to the next page with its paragraph.',
        place: 'outside-right',
      },
    ],
    render: (marks) => (
      <div className="tccSpread">
        <Page side="left" folio="26">
          <Lines from={6} count={6} last={70} />
          <Lines from={22} count={20} indentFirst />
          {marks[0]}
        </Page>
        <Page side="right" folio="27">
          <Lines from={6} count={18} last={55} />
          <Lines from={58} count={8} last={30} indentFirst />
          {marks[1]}
        </Page>
      </div>
    ),
  },
  {
    id: 'endings',
    title: '6 · Fix short endings, right after Tighten',
    guide: 'Short chapter endings · 2 → 0. Choose Tune next to “Chapter VI”.',
    pill: 'Pages 10–11 of 32',
    cues: [{
      mode: 'gone',
      box: { l: 8, t: 6, w: 84, h: 14 },
      note: 'This page had only 3 lines. They now fit on page 9.',
      tip: 'A chapter that ends with a few lines on a page of their own wastes paper and looks unfinished. Tighter spacing pulled them back onto page 9.',
      place: 'outside-left',
    }],
    render: (marks) => (
      <div className="tccSpread">
        <Page side="left" folio="10" caption="Blank verso">{marks}</Page>
        <Page side="right" folio="11">
          <span className="tccHeading" />
          <Lines from={22} count={18} last={50} indentFirst />
        </Page>
      </div>
    ),
  },
];

function MomentPanel({ moment, kind }: { moment: Moment; kind: Kind }) {
  const [hidden, setHidden] = useState<readonly number[]>([]);
  const [before, setBefore] = useState(false);
  const showMarks = kind !== 'now';
  const marks = moment.cues.map((spec, i) =>
    showMarks && !hidden.includes(i)
      ? <Mark key={i} kind={kind} spec={spec} before={before} setBefore={setBefore} onDismiss={() => setHidden([...hidden, i])} />
      : null,
  );
  return (
    <section className="tccPanel" data-kind={kind}>
      <h3>{moment.title}</h3>
      <div className="tccCanvas" data-moment={moment.id}>
        {moment.render(marks, before && showMarks, showMarks)}
        <span className="tccPill">{moment.pill}</span>
      </div>
      <div className="tccGuide">
        <p>{moment.guide}</p>
        {kind === 'c' && moment.cues.map((spec, i) => (
          <p key={i} className="tccGuideCue">
            <span className="tccSwatch" data-mode={spec.mode} />
            {spec.note}
          </p>
        ))}
        {kind === 'c' && moment.cues.some((s) => s.compare) && (
          <QSegmentedControl<'before' | 'after'>
            value={before ? 'before' : 'after'}
            onChange={(v) => setBefore(v === 'before')}
            ariaLabel="Compare"
            options={[{ value: 'before', label: 'Before' }, { value: 'after', label: 'After' }]}
          />
        )}
        <QButton size="sm" variant="primary">Next</QButton>
      </div>
    </section>
  );
}

function Board({ candidate }: { candidate: PolishCandidate }) {
  const kind: Kind = candidate.id === 'a' ? 'now' : (candidate.id as Kind);
  const [round, setRound] = useState(0);
  return (
    <div className="tccBoard" data-kind={kind}>
      <div className="tccBoardBar">
        <span>{candidate.note ?? candidate.label}</span>
        <QButton size="sm" variant="ghost" onClick={() => setRound(round + 1)}>
          <RotateCcw /> Replay
        </QButton>
      </div>
      <div className="tccGrid" key={round}>
        {MOMENTS.map((m) => <MomentPanel key={m.id} moment={m} kind={kind} />)}
      </div>
    </div>
  );
}

const topic: PolishTopic = {
  id: 'tutorial-change-cue',
  owner: 'Tutorial · Change cues',
  title: 'What changed',
  finding:
    'The learner did not see what each change did: the quotes before and after, the page numbers after Typeset, the lines left alone, the short page. Fast animations with no cue after.',
  layout: 'frames',
  inApp: false,
  candidates: [
    {
      id: 'a',
      label: 'Now',
      note: 'Today. Only the lone lines get a 5 s wash; after a change nothing on the page says where to look.',
    },
    {
      id: 'b',
      label: 'Mark and note (recommended)',
      note: 'One pulse, then a still outline on the spot with a short note. Solid: now here. Dashed: was here. Stays until Next or ×. Worse: on a phone the note covers a little of the page.',
    },
    {
      id: 'c',
      label: 'Spotlight',
      note: 'The page dims around the spot; the words sit in the guide card. Worse: dims the paper and hides the rest of the page; on a phone the words are far from the spot.',
    },
    {
      id: 'd',
      label: 'Mark and note, breathing',
      note: 'As B, but the outline keeps breathing while it stands. Worse: constant motion tires and soon goes unseen, and the workspace is no longer still. With reduced motion it is B.',
    },
  ],
  render: (candidate) => <Board candidate={candidate} />,
};

export default topic;
