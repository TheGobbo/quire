import type { NodeKind } from '@/client/types';
import type { MessageKey, Translate } from '@/i18n';

export const NODE_KIND_KEYS: Record<NodeKind, MessageKey> = {
  front_matter: 'structure.kind.front_matter',
  part: 'structure.kind.part',
  volume: 'structure.kind.volume',
  book: 'structure.kind.book',
  chapter: 'structure.kind.chapter',
  back_matter: 'structure.kind.back_matter',
};

/** The kinds a chapter takes in place; a chapter of another kind keeps its own as an option. */
const CHAPTER_KINDS: readonly NodeKind[] = ['chapter', 'front_matter', 'back_matter'];

const CONTAINER_KINDS: readonly NodeKind[] = ['part', 'volume', 'book'];

export function nodeKindOptions(kind: NodeKind, container: boolean, t: Translate) {
  const kinds = container ? CONTAINER_KINDS : CHAPTER_KINDS;
  return (kinds.includes(kind) ? kinds : [...kinds, kind]).map(
    (value) => ({ value, label: t(NODE_KIND_KEYS[value]) }),
  );
}
