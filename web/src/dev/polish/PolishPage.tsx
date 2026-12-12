import { useState } from 'react';
import styles from './polish.module.css';
import { POLISH_TOPICS, type PolishTopic } from './topic';

const THEMES = ['light', 'dark'] as const;

function frameSrc(topic: PolishTopic, theme: string, accent: string, candidateId?: string): string {
  const params = new URLSearchParams({ frame: topic.id, theme, accent });
  if (candidateId) params.set('v', candidateId);
  return `/polish.html?${params.toString()}`;
}

/** An iframe that grows to its document, unless the topic fixes the height. */
function Frame({ src, title, height }: { src: string; title: string; height?: number }) {
  return (
    <iframe
      className={styles.frame}
      src={src}
      title={title}
      loading="lazy"
      style={height ? { height } : undefined}
      onLoad={(event) => {
        if (height) return;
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

function TopicGrid({ topic }: { topic: PolishTopic }) {
  const accents = topic.accents ?? ['garnet'];
  const rows = topic.layout === 'frames' ? topic.candidates : [undefined];
  return (
    <>
      <p className={styles.finding}>{topic.finding}</p>
      <ol className={styles.legend}>
        {topic.candidates.map((candidate) => (
          <li key={candidate.id}>
            <b>{candidate.id.toUpperCase()}</b> {candidate.label}
            {candidate.note ? <span className={styles.note}> · {candidate.note}</span> : null}
          </li>
        ))}
      </ol>
      {rows.map((candidate) =>
        accents.map((accent) => (
          <section key={`${candidate?.id ?? 'all'}-${accent}`} className={styles.row}>
            <h2 className={styles.rowTitle}>
              {candidate ? `${candidate.id.toUpperCase()} · ${candidate.label} · ` : ''}
              {accent}
            </h2>
            <div className={styles.pair}>
              {THEMES.map((theme) => (
                <Frame
                  key={theme}
                  src={frameSrc(topic, theme, accent, candidate?.id)}
                  title={`${topic.title}, ${theme}, ${accent}`}
                  height={topic.frameHeight}
                />
              ))}
            </div>
          </section>
        )),
      )}
    </>
  );
}

/** `/polish`: every candidate of one topic at once, in Light and Dark. */
export function PolishPage() {
  const [topicId, setTopicId] = useState(
    () => new URLSearchParams(window.location.search).get('topic') ?? POLISH_TOPICS[0]?.id,
  );
  const topic = POLISH_TOPICS.find((item) => item.id === topicId);

  const select = (id: string) => {
    setTopicId(id);
    window.history.replaceState(null, '', `?topic=${id}`);
  };

  return (
    <div className={styles.page}>
      <header className={styles.topBar}>
        <h1 className={styles.title}>Quire Polish</h1>
        <nav className={styles.tabs} aria-label="Polish topics">
          {POLISH_TOPICS.map((item) => (
            <button
              key={item.id}
              type="button"
              className={styles.tab}
              aria-current={item.id === topicId ? 'page' : undefined}
              onClick={() => select(item.id)}
            >
              {item.title}
            </button>
          ))}
        </nav>
      </header>
      <main className={styles.main}>
        {topic ? <TopicGrid key={topic.id} topic={topic} /> : <p className={styles.finding}>No open topics.</p>}
      </main>
    </div>
  );
}
