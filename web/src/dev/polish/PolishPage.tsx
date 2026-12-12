import { useCallback, useEffect, useReducer, useRef, useState } from 'react';
import type { PolishFrameView } from './PolishFrame';
import styles from './polish.module.css';
import {
  POLISH_DECISION_EVENT,
  POLISH_TOPICS,
  polishDecisionsText,
  readPolishDecision,
  writePolishDecision,
  type PolishCandidate,
  type PolishTopic,
} from './topic';

type ThemeView = 'both' | 'light' | 'dark';

/** Re-renders when a pick or note changes, here or in another tab (the in-app switcher). */
function useDecisionChanges(): void {
  const [, bump] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    window.addEventListener('storage', bump);
    window.addEventListener(POLISH_DECISION_EVENT, bump);
    return () => {
      window.removeEventListener('storage', bump);
      window.removeEventListener(POLISH_DECISION_EVENT, bump);
    };
  }, []);
}

/** One specimen document. Switching candidate, accent or theme posts to it; nothing reloads. */
function SpecimenFrame({ topic, view }: { topic: PolishTopic; view: PolishFrameView }) {
  const ref = useRef<HTMLIFrameElement>(null);
  // The URL carries only the first view; later views arrive by message.
  const [src] = useState(() => {
    const params = new URLSearchParams({ frame: topic.id, theme: view.theme, accent: view.accent });
    if (view.candidate) params.set('v', view.candidate);
    return `/polish.html?${params.toString()}`;
  });
  const { theme, accent, candidate } = view;
  const post = useCallback(() => {
    ref.current?.contentWindow?.postMessage({ polishView: { theme, accent, candidate } }, window.location.origin);
  }, [theme, accent, candidate]);
  useEffect(post, [post]);

  return (
    <iframe
      ref={ref}
      className={styles.frame}
      src={src}
      title={`${topic.title}, ${theme}`}
      style={topic.frameHeight ? { height: topic.frameHeight } : undefined}
      onLoad={(event) => {
        post();
        if (topic.frameHeight) return;
        const frame = event.currentTarget;
        const doc = frame.contentDocument;
        if (!doc) return;
        const fit = () => {
          frame.style.height = `${doc.documentElement.scrollHeight}px`;
        };
        new ResizeObserver(fit).observe(doc.body);
        fit();
      }}
    />
  );
}

function Choice<T extends string>({
  label,
  options,
  value,
  onChange,
}: {
  label: string;
  options: readonly { id: T; text: string; title?: string; mark?: boolean }[];
  value: T;
  onChange: (id: T) => void;
}) {
  return (
    <div className={styles.choice} role="group" aria-label={label}>
      <span className={styles.choiceLabel}>{label}</span>
      {options.map((option) => (
        <button
          key={option.id}
          type="button"
          className={styles.button}
          aria-pressed={option.id === value}
          title={option.title}
          onClick={() => onChange(option.id)}
        >
          {option.text}
          {option.mark ? ' ✓' : ''}
        </button>
      ))}
    </div>
  );
}

function TopicBoard({ topic }: { topic: PolishTopic }) {
  const accents = topic.accents ?? ['garnet'];
  const oneOnly = topic.layout === 'frames' || Boolean(topic.url);
  const [candidateId, setCandidateId] = useState(() => readPolishDecision(topic).pick ?? topic.candidates[0].id);
  const [accent, setAccent] = useState<string>(accents[0]);
  const [themeView, setThemeView] = useState<ThemeView>('both');
  const [sideBySide, setSideBySide] = useState(!oneOnly);
  const decision = readPolishDecision(topic);
  const candidate: PolishCandidate = topic.candidates.find((c) => c.id === candidateId) ?? topic.candidates[0];

  // Left and Right step through the candidates, unless the owner is typing a note.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
      if (event.target instanceof HTMLElement && event.target.closest('input, textarea, select')) return;
      const index = topic.candidates.findIndex((c) => c.id === candidate.id);
      const step = event.key === 'ArrowRight' ? 1 : topic.candidates.length - 1;
      setCandidateId(topic.candidates[(index + step) % topic.candidates.length].id);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [topic, candidate.id]);

  const themes = themeView === 'both' ? (['light', 'dark'] as const) : ([themeView] as const);
  const picked = decision.pick === candidate.id;

  return (
    <>
      <p className={styles.finding}>{topic.finding}</p>
      <div className={styles.controls}>
        <Choice
          label="Candidate"
          value={candidate.id}
          onChange={setCandidateId}
          options={topic.candidates.map((c) => ({
            id: c.id,
            text: c.id.toUpperCase(),
            title: c.label,
            mark: decision.pick === c.id,
          }))}
        />
        {accents.length > 1 ? (
          <Choice
            label="Accent"
            value={accent}
            onChange={setAccent}
            options={accents.map((id) => ({ id: id as string, text: id[0].toUpperCase() + id.slice(1) }))}
          />
        ) : null}
        <Choice
          label="Theme"
          value={themeView}
          onChange={setThemeView}
          options={[
            { id: 'both', text: 'Both' },
            { id: 'light', text: 'Light' },
            { id: 'dark', text: 'Dark' },
          ]}
        />
        {oneOnly ? null : (
          <Choice
            label="Show"
            value={sideBySide ? 'all' : 'one'}
            onChange={(id) => setSideBySide(id === 'all')}
            options={[
              { id: 'all', text: 'All side by side' },
              { id: 'one', text: 'One at a time' },
            ]}
          />
        )}
      </div>
      <div className={styles.current}>
        <p className={styles.currentText}>
          <b>{candidate.id.toUpperCase()}</b> {candidate.label}
          {candidate.note ? <span className={styles.note}> · {candidate.note}</span> : null}
        </p>
        <button
          type="button"
          className={styles.button}
          aria-pressed={picked}
          onClick={() => writePolishDecision(topic, { pick: picked ? null : candidate.id })}
        >
          {picked ? `Picked ${candidate.id.toUpperCase()} ✓` : `Pick ${candidate.id.toUpperCase()}`}
        </button>
        <input
          className={styles.noteInput}
          type="text"
          aria-label={`Note on ${topic.title}`}
          placeholder="Note for the general (optional)"
          value={decision.note}
          onChange={(event) => writePolishDecision(topic, { note: event.target.value })}
        />
      </div>
      <div className={styles.pair}>
        {themes.map((theme) =>
          topic.url ? (
            <iframe
              key={theme}
              className={styles.frame}
              src={topic.url(candidate, { theme, accent })}
              title={`${topic.title}, ${theme}`}
              style={{ height: topic.frameHeight ?? 720 }}
            />
          ) : (
            <SpecimenFrame
              key={theme}
              topic={topic}
              view={{ theme, accent, candidate: sideBySide ? null : candidate.id }}
            />
          ),
        )}
      </div>
    </>
  );
}

/** The owner's picks as text, ready to paste to the Polish Major or into a general's thread. */
function Picks() {
  const ref = useRef<HTMLTextAreaElement>(null);
  const [copiedText, setCopiedText] = useState<string | null>(null);
  const text = polishDecisionsText();
  const picked = POLISH_TOPICS.filter((topic) => readPolishDecision(topic).pick).length;

  // The tailnet URL is plain http, where `navigator.clipboard` does not exist: copy by selection.
  const copy = () => {
    const area = ref.current;
    if (!area) return;
    area.select();
    setCopiedText(document.execCommand('copy') ? text : null);
  };

  return (
    <section className={styles.picks} aria-label="Your picks">
      <h2 className={styles.picksTitle}>
        Your picks: {picked} of {POLISH_TOPICS.length}
      </h2>
      <textarea
        ref={ref}
        className={styles.picksText}
        readOnly
        rows={Math.max(2, text.split('\n').length)}
        value={text}
        placeholder="Pick a candidate on any topic and it is listed here."
      />
      <button type="button" className={styles.button} disabled={!text} onClick={copy}>
        {text && copiedText === text ? 'Copied ✓' : 'Copy picks'}
      </button>
      <span className={styles.note}> Paste them to the Polish Major, who passes each line to its general.</span>
    </section>
  );
}

/** `/polish`: every open decision of every general, one candidate at a time or side by side. */
export function PolishPage() {
  useDecisionChanges();
  const [topicId, setTopicId] = useState(
    () => new URLSearchParams(window.location.search).get('topic') ?? POLISH_TOPICS[0]?.id,
  );
  const topic = POLISH_TOPICS.find((item) => item.id === topicId);
  const owners = [...new Set(POLISH_TOPICS.map((item) => item.owner ?? 'Polish'))];

  const select = (id: string) => {
    setTopicId(id);
    window.history.replaceState(null, '', `?topic=${id}`);
  };

  return (
    <div className={styles.page}>
      <header className={styles.topBar}>
        <h1 className={styles.title}>Quire Polish</h1>
        <nav className={styles.tabs} aria-label="Open decisions, by thread">
          {owners.map((owner) => (
            <div key={owner} className={styles.group}>
              <span className={styles.groupLabel}>{owner}</span>
              {POLISH_TOPICS.filter((item) => (item.owner ?? 'Polish') === owner).map((item) => {
                const pick = readPolishDecision(item).pick;
                return (
                  <button
                    key={item.id}
                    type="button"
                    className={styles.button}
                    aria-current={item.id === topicId ? 'page' : undefined}
                    onClick={() => select(item.id)}
                  >
                    {item.title}
                    {pick ? ` · ${pick.toUpperCase()} ✓` : ''}
                  </button>
                );
              })}
            </div>
          ))}
        </nav>
      </header>
      <main className={styles.main}>
        {topic ? <TopicBoard key={topic.id} topic={topic} /> : <p className={styles.finding}>No open decisions.</p>}
        <Picks />
      </main>
    </div>
  );
}
