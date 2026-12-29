import type { Meta, StoryObj } from '@storybook/react';
import { scheduledTask } from '@/components/schedule/fixtures';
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
    onTasks: () => {},
    onChanged: () => {},
  },
} satisfies Meta<typeof ChatHeader>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Open: Story = {};

export const WithTasks: Story = {
  args: {
    chat: storyChat(3, {
      title: 'Дежурство',
      scheduled: [scheduledTask(1, 'Проверка сайта'), scheduledTask(2, 'Сводка за день')],
    }),
  },
};

export const Archived: Story = {
  args: { chat: storyChat(2, { title: 'Старый чат', state: 'CLOSED', read_only: 'archived' }) },
};
