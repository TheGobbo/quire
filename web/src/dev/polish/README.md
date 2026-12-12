# Polish harness (dev only)

Visual decisions are compared inside the real app, with real components and tokens. Nothing in
this folder ships: `polish.html` is not a build input, and `main.tsx` mounts the switcher only
under `import.meta.env.DEV`.

## A topic is one file

`topics/<topic>.tsx` default-exports a `PolishTopic` (see `topic.ts`). Put its candidate styles
beside it in `topics/<topic>.css` and import that file from the topic. One topic, one owner:
never edit another topic's files.

```tsx
import { QButton } from '@/ui';
import type { PolishTopic } from '../topic';
import './focus-ring.css';

const topic: PolishTopic = {
  id: 'focus-ring',
  title: 'Focus ring',
  finding: 'Focus disappears on checked switches.',
  candidates: [
    { id: 'a', label: 'Now' },
    { id: 'b', label: 'Halo 3px', note: 'Same ring on fills and fields' },
  ],
  render: () => <QButton>Save</QButton>,
};
export default topic;
```

- `a` is always the app as it is now and has no styles.
- `render` is the specimen. It gets the candidate, so candidates may differ in markup as well
  as in styles.
- `accents` adds a pair of frames per accent. `layout: 'frames'` gives each candidate its own
  frame, for dialogs, portals and whole-page variants; set `frameHeight` with it.

## Candidate styles

Scope every rule to the attribute, with no `:root` or `html` in front:

```css
[data-polish-focus-ring='b'] .someClass { ... }
[data-polish-focus-ring='b'] { --q-focus-reach: 5px; }
```

The same rule then works in both places: on the polish page the attribute sits on the wrapper
of each candidate cell (or on `<html>` of a `frames` frame), and in the app the switcher sets it
on `<html>`. A token that `tokens.css` derives from another token at `:root` does not follow an
override made on a cell wrapper; override the derived token too, or use `layout: 'frames'`.
A dark-only rule needs both forms:
`:root[data-theme='dark'] [data-polish-x='b'], :root[data-theme='dark'][data-polish-x='b']`.

A candidate that changes behaviour (not only styles) may read the attribute from production
code while the decision is open: `document.documentElement.getAttribute('data-polish-x')`, read
at the moment of the action so the switcher takes effect without a reload.

## Where the owner looks

- `/polish?topic=<topic>`: every candidate at once, Light and Dark side by side.
- Any real screen: the floating **Polish** panel (bottom right) lists the open topics with one
  button per candidate. Picks persist in `localStorage` (`quire.polish.<topic>`).

## Closing a topic

Apply the pick in production code (in the shared token or primitive that owns it), then delete
`topics/<topic>.*` and every `data-polish-<topic>` hook. `polishLeak.test.ts` fails `make check`
while a hook remains outside this folder, so an open decision cannot land.
