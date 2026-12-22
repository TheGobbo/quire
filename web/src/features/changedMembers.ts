/** The members of `after` that differ from `before`, or `null` when none does. */
export function changedMembers<T extends object>(before: T, after: T): Partial<T> | null {
  const changed: Partial<T> = {};
  for (const key in after) {
    if (after[key] !== before[key]) changed[key] = after[key];
  }
  return Object.keys(changed).length ? changed : null;
}
