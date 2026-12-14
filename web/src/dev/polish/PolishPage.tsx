import { useCallback, useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { ACCENT_PRESETS, DEFAULT_ACCENT } from '@/theme/accents';
import styles from './polish.module.css';
import { polishStageName } from './polishStage';
import {
  POLISH_DECISION_EVENT,
  POLISH_SCREENS,
  POLISH_TOPICS,
  polishDecisionsText,
  readPolishDecision,
  writePolishDecision,
  type PolishCandidate,
  type PolishFrameView,
  type PolishScreenId,
  type PolishTopic,
} from './topic';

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

type ThemeView = 'both' | 'light' | 'dark';
type StageKind = 'specimen' | 'app';
type Screen = (typeof POLISH_SCREENS)[number];

/** What the owner last chose on the board. It carries over from topic to topic. */
interface BoardRoom {
  accent: string;
  themeView: ThemeView;
  /** `null` until the owner picks a screen: each topic then opens on its own default. */
  screenId: PolishScreenId | null;
}

function oneOf<T extends string>(value: string | null, allowed: readonly T[]): T | null {
  return allowed.includes(value as T) ? (value as T) : null;
}

/** The width an element has to offer, kept current as the window changes. */
function useAvailableWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const measure = () => setWidth(element.clientWidth);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, width];
}

/**
 * One document at exactly the screen's size, scaled down to fit the board. Its height is the
 * screen's height and never follows the content: what does not fit scrolls, as in a window.
 * Switching candidate, accent or theme posts to the document; nothing reloads.
 */
function Stage({
  label,
  src,
  name,
  screen,
  scale,
  view,
}: {
  label: string;
  src: string;
  /** The window name, for a Live app frame. */
  name?: string;
  screen: Screen;
  scale: number;
  view: PolishFrameView;
}) {
  const ref = useRef<HTMLIFrameElement>(null);
  const { theme, accent, candidate } = view;
  const post = useCallback(() => {
    ref.current?.contentWindow?.postMessage({ polishView: { theme, accent, candidate } }, window.location.origin);
  }, [theme, accent, candidate]);
  useEffect(post, [post]);

  // A Live app frame says when it is ready to listen, which may be after its `load` event.
  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      if (event.source !== ref.current?.contentWindow || event.origin !== window.location.origin) return;
      if ((event.data as { polishStageReady?: unknown } | null)?.polishStageReady) post();
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [post]);

  const percent = Math.round(scale * 100);
  return (
    <figure className={styles.stage}>
      <figcaption className={styles.stageLabel}>
        {label} · {screen.label} {screen.width} × {screen.height}
        {percent < 100 ? ` · shown at ${percent}%` : ''}
      </figcaption>
      <div className={styles.stageBox} style={{ width: screen.width * scale, height: screen.height * scale }}>
        <iframe
          ref={ref}
          className={styles.frame}
          src={src}
          name={name}
          title={label}
          style={{ width: screen.width, height: screen.height, transform: `scale(${scale})` }}
          onLoad={post}
        />
      </div>
    </figure>
  );
}

/** The real app in a frame. The window name is fixed at mount: it only carries the first view. */
function AppStage(props: { topic: PolishTopic; label: string; screen: Screen; scale: number; view: PolishFrameView }) {
  const { topic, view } = props;
  const [name] = useState(() => polishStageName(topic.id, view));
  return <Stage {...props} src={topic.appPath ?? '/studio'} name={name} />;
}

/** A topic's specimen document. Its URL carries only the first view; later ones arrive by message. */
function SpecimenStage(props: { topic: PolishTopic; label: string; screen: Screen; scale: number; view: PolishFrameView }) {
  const { topic, view } = props;
  const [src] = useState(() => {
    const params = new URLSearchParams({ frame: topic.id, theme: view.theme, accent: view.accent });
    if (view.candidate) params.set('v', view.candidate);
    return `/polish.html?${params.toString()}`;
  });
  return <Stage {...props} src={src} />;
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

function TopicBoard({
  topic,
  room,
  onRoom,
}: {
  topic: PolishTopic;
  room: BoardRoom;
  onRoom: (change: Partial<BoardRoom>) => void;
}) {
  const hasSpecimen = Boolean(topic.render) || Boolean(topic.url);
  const hasApp = topic.inApp !== false;
  const oneOnly = topic.layout === 'frames' || Boolean(topic.url);
  const [candidateId, setCandidateId] = useState(() => {
    const params = new URLSearchParams(window.location.search);
    const requested = params.get('topic') === topic.id ? params.get('v') : null;
    return oneOf(requested, topic.candidates.map((c) => c.id)) ?? readPolishDecision(topic).pick ?? topic.candidates[0].id;
  });
  const [kind, setKind] = useState<StageKind>(() => {
    const asked = oneOf(new URLSearchParams(window.location.search).get('view'), ['specimen', 'app'] as const);
    const wanted = asked ?? topic.judgeIn ?? 'specimen';
    if (wanted === 'app') return hasApp ? 'app' : 'specimen';
    return hasSpecimen ? 'specimen' : 'app';
  });
  const [sideBySide, setSideBySide] = useState(!oneOnly);
  const [pairRef, available] = useAvailableWidth();
  const decision = readPolishDecision(topic);
  const candidate: PolishCandidate = topic.candidates.find((c) => c.id === candidateId) ?? topic.candidates[0];
  const screen = POLISH_SCREENS.find((s) => s.id === (room.screenId ?? topic.screen ?? 'wide')) ?? POLISH_SCREENS[0];
  const { accent, themeView } = room;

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

  // The app runs once: two copies would contend for the same browser storage.
  const appTheme: PolishFrameView['theme'] = themeView === 'dark' ? 'dark' : 'light';
  const themes: readonly PolishFrameView['theme'][] =
    kind === 'app' ? [appTheme] : themeView === 'both' ? ['light', 'dark'] : [themeView];
  // The stage box has a 1px border on each side.
  const scale = available > 0 ? Math.min(1, (available - 2) / screen.width) : 1;
  const picked = decision.pick === candidate.id;
  const themeLabel = (theme: 'light' | 'dark') => `${topic.title}, ${theme === 'dark' ? 'Dark' : 'Light'}`;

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
        <Choice
          label="Screen"
          value={screen.id}
          onChange={(id) => onRoom({ screenId: id })}
          options={POLISH_SCREENS.map((s) => ({ id: s.id, text: s.label, title: `${s.width} × ${s.height}` }))}
        />
        <Choice
          label="Accent"
          value={accent}
          onChange={(id) => onRoom({ accent: id })}
          options={ACCENT_PRESETS.map((preset) => ({
            id: preset.id as string,
            text: preset.id[0].toUpperCase() + preset.id.slice(1),
          }))}
        />
        <Choice
          label="Theme"
          value={kind === 'app' ? appTheme : themeView}
          onChange={(id) => onRoom({ themeView: id })}
          options={[
            ...(kind === 'app' ? [] : [{ id: 'both' as const, text: 'Both' }]),
            { id: 'light' as const, text: 'Light' },
            { id: 'dark' as const, text: 'Dark' },
          ]}
        />
        {hasSpecimen && hasApp ? (
          <Choice
            label="View"
            value={kind}
            onChange={setKind}
            options={[
              { id: 'specimen', text: 'Specimen', title: 'The part in question, on its own' },
              { id: 'app', text: 'Live app', title: 'The real app with this candidate switched on' },
            ]}
          />
        ) : null}
        {oneOnly || kind === 'app' ? null : (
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
      <div ref={pairRef} className={styles.pair}>
        {themes.map((theme) => {
          const shared = { topic, label: themeLabel(theme), screen, scale };
          if (kind === 'app') {
            return <AppStage key="app" {...shared} view={{ theme, accent, candidate: candidate.id }} />;
          }
          if (topic.url) {
            const view = { theme, accent, candidate: candidate.id };
            return <Stage key={theme} {...shared} src={topic.url(candidate, { theme, accent })} view={view} />;
          }
          return (
            <SpecimenStage
              key={theme}
              {...shared}
              view={{ theme, accent, candidate: sideBySide ? null : candidate.id }}
            />
          );
        })}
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

/**
 * `/polish`: every open decision of every general. Every topic gets the same controls: candidate,
 * screen, accent and theme. `?topic=`, `screen=`, `accent=`, `theme=` and `view=` open it on a given view.
 */
export function PolishPage() {
  useDecisionChanges();
  const [topicId, setTopicId] = useState(
    () => new URLSearchParams(window.location.search).get('topic') ?? POLISH_TOPICS[0]?.id,
  );
  const [room, setRoom] = useState<BoardRoom>(() => {
    const params = new URLSearchParams(window.location.search);
    return {
      accent: oneOf(params.get('accent'), ACCENT_PRESETS.map((preset) => preset.id)) ?? DEFAULT_ACCENT,
      themeView: oneOf(params.get('theme'), ['both', 'light', 'dark'] as const) ?? 'both',
      screenId: oneOf(params.get('screen'), POLISH_SCREENS.map((screen) => screen.id)),
    };
  });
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
        {topic ? (
          <TopicBoard
            key={topic.id}
            topic={topic}
            room={room}
            onRoom={(change) => setRoom((prev) => ({ ...prev, ...change }))}
          />
        ) : (
          <p className={styles.finding}>No open decisions.</p>
        )}
        <Picks />
      </main>
    </div>
  );
}
