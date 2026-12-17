import type { PolishTopic } from '../topic';
import './tool-intro.css';

const topic: PolishTopic = {
  id: 'tool-intro',
  owner: 'Polish · Tutorial run',
  title: 'Tool introductions',
  finding:
    'A new user met Smart Typography and the Craft Inspector without knowing what those windows ' +
    'are or what the Inspector numbers mean. Open each panel to read its one-line introduction.',
  layout: 'frames',
  judgeIn: 'app',
  appPath: '/studio?tutorial=1&runtime=wasm',
  candidates: [
    { id: 'a', label: 'Now', note: 'No introduction. The title alone names the panel.' },
    { id: 'b', label: 'Always shown', note: 'One line under the panel title, every time.' },
    {
      id: 'c',
      label: 'Until first use',
      note: 'Shown until the first press on a control in the panel. Gone from the next opening.',
    },
  ],
};

export default topic;
