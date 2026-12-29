import type { Meta, StoryObj } from '@storybook/react';
import { ThreadPanel } from './ThreadPanel';
import { reviewer, storyMessages, storyPeople, storyThread } from './fixtures.stories-data';

const noop = () => {};
const origin = { author: 'coder', message: storyMessages[5] };

const meta = {
  title: 'chat/ThreadPanel',
  component: ThreadPanel,
  args: {
    thread: storyThread,
    origin,
    users: storyPeople,
    invitable: [reviewer],
    shortcuts: [],
    canWrite: true,
    onClose: noop,
    onOpenThread: noop,
    onStartThread: noop,
    onStarted: noop,
    onChanged: noop,
  },
  decorators: [
    (Story) => (
      <div className="relative flex h-[640px] justify-end">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof ThreadPanel>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Open: Story = {};

/** Нить внутри нити: есть возврат на уровень выше. */
export const Nested: Story = { args: { onBack: noop } };

/** Новая нить от сообщения. */
export const Starting: Story = { args: { thread: null } };
