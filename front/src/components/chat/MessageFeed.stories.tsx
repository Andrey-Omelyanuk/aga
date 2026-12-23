import type { Meta, StoryObj } from '@storybook/react';
import { MessageFeed } from './MessageFeed';
import { coder, storyMessages, storyPeople, storySteps, storyThread } from './fixtures.stories-data';

const noop = () => {};

const meta = {
  title: 'chat/MessageFeed',
  component: MessageFeed,
  args: {
    feedId: 1,
    messages: storyMessages,
    participants: storyPeople,
    threads: [storyThread],
    actions: { onReply: noop, onStartThread: noop },
    onOpenThread: noop,
  },
  decorators: [
    (Story) => (
      <div className="flex h-[640px] flex-col">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof MessageFeed>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Реплики по авторам и дням, свёрнутые шаги агента, вопрос, нить. */
export const Conversation: Story = {};

/** Агент работает: в свёрнутом блоке — последняя команда. */
export const Working: Story = { args: { messages: storySteps, threads: [], workers: [coder] } };

/** Чат закрыт или чужой: действий у сообщений нет. */
export const ReadOnly: Story = { args: { actions: undefined } };

export const Empty: Story = { args: { messages: [], threads: [] } };
