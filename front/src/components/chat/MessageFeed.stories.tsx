import type { Meta, StoryObj } from '@storybook/react';
import { runInAction } from 'mobx';
import me from '@/services/me';
import { MessageFeed } from './MessageFeed';
import { bob, coder, msg, storyMessages, storyPeople, storySteps, storyThread } from './fixtures.stories-data';

const noop = () => {};

const meta = {
  title: 'chat/MessageFeed',
  component: MessageFeed,
  args: {
    feedId: 1,
    messages: storyMessages,
    participants: storyPeople,
    threads: [storyThread],
    actions: { onReply: noop, onStartThread: noop, onAnswered: noop },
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

/** Бот-админ просит ключ: поле под вопросом, а прежний ключ в чате — `***`. */
export const WantsSecret: Story = {
  args: {
    threads: [],
    messages: [
      msg(bob, 12, 'Подключи OpenRouter и задай секрет TOKEN проекта shop'),
      msg(coder, 11, 'Нужно значение секрета TOKEN проекта «shop». Введите его в поле под этим сообщением, а не в чат.'),
      msg(bob, 10, '`***`'),
      msg(coder, 9, 'Нужен ключ к подключению «OpenRouter». Введите его в поле под этим сообщением, а не в чат.', {
        pending_question: true,
        wants_secret: true,
      }),
    ],
  },
  // Поле показано только админу.
  beforeEach: () => {
    const setUser = (user: typeof me.user) => runInAction(() => (me.user = user));
    setUser({ ...bob, kind: 'human', is_super_user: true });
    return () => setUser(null);
  },
};

/** Чат закрыт или чужой: действий у сообщений нет. */
export const ReadOnly: Story = { args: { actions: undefined } };

export const Empty: Story = { args: { messages: [], threads: [] } };
