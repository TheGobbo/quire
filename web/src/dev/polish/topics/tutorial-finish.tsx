import type { PolishTopic } from '../topic';
import './tutorial-finish.css';

const topic: PolishTopic = {
  id: 'tutorial-finish',
  owner: 'Polish · Tutorial run',
  title: 'Tutorial finish',
  finding:
    'A new user expected a pop-up at the end of the tutorial. Today the last Next turns the ' +
    'guide into a finish card, with one confetti burst. Use the step list to jump to the last ' +
    'step, finish it, and press Next. The sound stays off in every candidate.',
  layout: 'frames',
  judgeIn: 'app',
  appPath: '/studio?tutorial=1&runtime=wasm',
  candidates: [
    { id: 'a', label: 'Now', note: 'The finish card in the guide, one confetti burst.' },
    {
      id: 'b',
      label: 'Pop-up',
      note: 'A centred dialog with the same title, result and actions, and a second burst. Closing it keeps the card.',
    },
    { id: 'c', label: 'Card, more confetti', note: 'The finish card in the guide, with a second burst.' },
  ],
};

export default topic;
