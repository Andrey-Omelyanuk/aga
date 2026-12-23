import type { Meta, StoryObj } from '@storybook/react';
import { ChatList } from './ChatList';
import { storyChats } from './fixtures.stories-data';

const meta = {
  title: 'chat/ChatList',
  component: ChatList,
  args: { chats: storyChats, currentId: 3, onSelect: () => {} },
  decorators: [
    (Story) => (
      <div className="w-64 border-r border-border">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof ChatList>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Группы, статусы и непрочитанное; закрытые свёрнуты. */
export const Groups: Story = {};

/** Свёрнутая боковая панель. */
export const Compact: Story = {
  args: { compact: true },
  decorators: [
    (Story) => (
      <div className="w-14">
        <Story />
      </div>
    ),
  ],
};
