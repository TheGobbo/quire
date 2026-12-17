import type { PolishTopic } from '../topic';

const topic: PolishTopic = {
  id: 'tutorial-dim',
  owner: 'Polish · Tutorial run',
  title: 'When the page dims',
  finding:
    'A new user lost track of where to look. Today the page dims around the ringed control only ' +
    'when the learner presses Show me where, and on the two welcome screens of a fresh start. ' +
    'In B and C a dim the learner did not ask for lasts about 2 s, any input ends it, and ' +
    'reduced motion skips it.',
  layout: 'frames',
  judgeIn: 'app',
  appPath: '/studio?tutorial=1&runtime=wasm',
  candidates: [
    { id: 'a', label: 'Now', note: 'Dims only on Show me where and on the welcome screens.' },
    { id: 'b', label: 'First step only', note: 'Also dims once when the guide opens, on its first task.' },
    {
      id: 'c',
      label: 'Start of each step',
      note: 'Dims as each step begins and after 9 s without input. Never on Back.',
    },
  ],
};

export default topic;
