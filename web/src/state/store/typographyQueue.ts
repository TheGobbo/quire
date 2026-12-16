import { mergeTypographyPatch } from './helpers';
import type { PendingTypography } from './types';

type Intent = PendingTypography['intents'][number];

export function settleTypography(entry: PendingTypography, ok: boolean, message?: string, field?: string) {
  // Overlapping edits share the verdict. Every caller must receive it even if one declines.
  let accepted = true;
  for (const intent of entry.intents) {
    for (const resolve of intent.resolvers) {
      if (!resolve(ok, message, field)) accepted = false;
    }
  }
  return accepted;
}

/**
 * Only a confirmed refusal reaches here. Preserve individual calls, but keep
 * overlapping writes together so a cleared or superseded value never reaches Undo.
 */
export function splitRefusedTypography(entry: PendingTypography): PendingTypography[] {
  if (entry.guard || entry.intents.length < 2) return [];
  const groups: Intent[] = [];
  for (const intent of entry.intents) {
    let current = { patch: intent.patch, resolvers: [...intent.resolvers] };
    for (let i = groups.length - 1; i >= 0; --i) {
      const prior = groups[i];
      const patch = mergeTypographyPatch(prior.patch, current.patch);
      // Reapplying an independent edit leaves the merged value unchanged. Use
      // the same merge for resets that clear other keys and for partial maps.
      const merged = JSON.stringify(patch);
      if (merged !== JSON.stringify(prior.patch) &&
          merged === JSON.stringify(mergeTypographyPatch(patch, prior.patch))) continue;
      const [keep, append] = prior.resolvers.length >= current.resolvers.length
        ? [prior, current] : [current, prior];
      for (const resolve of append.resolvers) keep.resolvers.push(resolve);
      current = { patch, resolvers: keep.resolvers };
      groups.splice(i, 1);
    }
    groups.push(current);
  }
  if (groups.length < 2) return [];
  const middle = Math.floor(groups.length / 2);
  return [groups.slice(0, middle), groups.slice(middle)].map((intents) => ({
    ...entry,
    patch: intents.map((intent) => intent.patch).reduce(mergeTypographyPatch),
    intents,
  }));
}
