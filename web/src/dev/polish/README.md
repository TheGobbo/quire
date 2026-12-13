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
    { id: 'b', label: 'Ring 3px', note: 'Same ring on fills and fields' },
  ],
  render: () => <QButton>Save</QButton>,
};
export default topic;
```

- `owner` is the title of your thread (`Polish · Room accent`). It groups the tabs on the page
  and labels the owner's copied picks, so always set it.
- `a` is always the app as it is now and has no styles.
- `render` is the specimen. It gets the candidate, so candidates may differ in markup as well
  as in styles.
- `layout: 'frames'` shows one candidate at a time with the attribute on the frame's `<html>`,
  for dialogs, portals and whole-page variants.
- `screen` is the screen the board opens the topic on (`wide`, `tight` or `phone`; default
  `wide`). Set it when the decision is about one size, for example `phone` for a sheet.
- `judgeIn: 'app'` opens the board on the Live app view. Set it when the specimen can only
  describe the change and the owner has to try it in the running app (a flow, a behaviour).
  `appPath` is the page that view opens (default `/studio`).
- `url` replaces the specimen with a real page for each candidate, for a decision on a static
  page outside React (the landing): `url: (candidate) => \`/?fit=${candidate.id}\``.

## Every topic gets the same board

The board gives every topic the same controls, and a topic cannot turn one off:

- **Screen**: Web wide (1366 × 768), Web tight (1024 × 768), Phone (390 × 844). The frame is
  exactly that size, so media and container queries answer as in the app, and the board scales
  it down to fit. The height is the screen's height and never follows the content: what does
  not fit scrolls, as in a window. A specimen must therefore work at all three sizes: fill the
  frame the way the real surface fills a window, and never set a height for the frame.
- **Accent**: every preset. Build candidates from tokens so each accent shows them truthfully.
- **Theme**: Light, Dark, or both.
- **View**: Specimen, or Live app, which is the real app in the frame with the candidate
  switched on and every other open topic left as the app is now. Live app is offered unless the
  topic sets `inApp: false`.

`/polish?topic=<topic>&screen=phone&accent=indigo&theme=dark&view=app` opens a given view.

## Candidate styles

Scope every rule to the attribute, with no `:root` or `html` in front:

```css
[data-polish-focus-ring='b'] .someClass { ... }
[data-polish-focus-ring='b'] { --q-focus-w: 3px; }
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

- `/polish?topic=<topic>`: the decision board. Tabs are grouped by thread; buttons (or the
  Left and Right keys) step through the candidates, and the screen, accent and theme switch
  without a reload; a `cells` topic can also show every candidate side by side. **Pick** records the choice, with an
  optional note, and **Copy picks** gives the owner every pick as text to paste to the Major.
- Any real screen: the floating **Polish** panel (bottom right) lists the open topics with one
  button per candidate, and **Pick** records the variant on screen. The variant on screen
  persists in `localStorage` (`quire.polish.<topic>`), the pick in `quire.polishPick.<topic>`.

## Closing a topic

Apply the pick in production code (in the shared token or primitive that owns it), then delete
`topics/<topic>.*` and every `data-polish-<topic>` hook. `polishLeak.test.ts` fails `make check`
while a hook remains outside this folder, so an open decision cannot land.
