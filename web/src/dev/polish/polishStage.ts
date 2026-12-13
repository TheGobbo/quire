import {
  lockPolishRoot,
  parsePolishView,
  POLISH_TOPICS,
  polishAttribute,
  polishRootAttributes,
  type PolishFrameView,
} from './topic';

/**
 * The board's Live app view: the real app in a frame, driven by the board. The frame's window
 * name marks it and carries the first view, so the right theme and candidate are on `<html>`
 * before the app paints; later views arrive by message.
 */
const STAGE_PREFIX = 'quire-polish-stage:';

interface StageName {
  topic: string;
  view: PolishFrameView;
}

/** The window name for a Live app frame of `topicId`, opening on `view`. */
export function polishStageName(topicId: string, view: PolishFrameView): string {
  return STAGE_PREFIX + JSON.stringify({ topic: topicId, view } satisfies StageName);
}

function readStageName(): StageName | null {
  if (!window.name.startsWith(STAGE_PREFIX)) return null;
  try {
    const parsed = JSON.parse(window.name.slice(STAGE_PREFIX.length)) as Partial<StageName>;
    const view = parsePolishView(parsed.view);
    return typeof parsed.topic === 'string' && view ? { topic: parsed.topic, view } : null;
  } catch {
    return null;
  }
}

/**
 * In a Live app frame, shows what the board asks for and returns `true`. Every other open
 * topic stays on the app as it is now, so the owner judges one decision at a time.
 */
export function followPolishBoard(): boolean {
  const stage = readStageName();
  if (!stage) return false;
  const others = Object.fromEntries(
    POLISH_TOPICS.filter((topic) => topic.id !== stage.topic).map((topic) => [polishAttribute(topic.id), null]),
  );
  let release = lockPolishRoot({ ...others, ...polishRootAttributes(stage.topic, stage.view) });
  window.addEventListener('message', (event) => {
    if (event.origin !== window.location.origin || event.source !== window.parent) return;
    const view = parsePolishView((event.data as { polishView?: unknown } | null)?.polishView);
    if (!view) return;
    release();
    release = lockPolishRoot({ ...others, ...polishRootAttributes(stage.topic, view) });
  });
  // The app may finish loading after the board's first post: ask for the current view.
  window.parent.postMessage({ polishStageReady: stage.topic }, window.location.origin);
  return true;
}
