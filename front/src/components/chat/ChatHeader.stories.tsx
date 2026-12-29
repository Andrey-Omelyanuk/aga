import type { Meta, StoryObj } from '@storybook/react';
import { ChatHeader } from './ChatHeader';
import { storyChat } from './fixtures.stories-data';

const meta = {
  title: 'chat/ChatHeader',
  component: ChatHeader,
  args: {
    chat: storyChat(1, { title: 'Токен после смены пароля' }),
    projectName: 'mobx-model-ui',
    onBack: () => {},
    openPlans: 2,
    onPlans: () => {},
    onChanged: () => {},
  },
} satisfies Meta<typeof ChatHeader>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Open: Story = {};

export const Archived: Story = {
  args: { chat: storyChat(2, { title: 'Старый чат', state: 'CLOSED', read_only: 'archived' }) },
};
