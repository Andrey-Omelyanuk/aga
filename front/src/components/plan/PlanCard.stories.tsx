import type { Meta, StoryObj } from '@storybook/react';
import { MemoryRouter } from 'react-router-dom';
import { plan, planItem } from './fixtures';
import { PlanCard } from './PlanCard';

const meta = {
  title: 'plan/PlanCard',
  component: PlanCard,
  args: { plan: plan(1, 'Вход без пароля'), onChanged: () => {} },
  decorators: [
    (Story) => (
      <MemoryRouter>
        <div className="max-w-md">
          <Story />
        </div>
      </MemoryRouter>
    ),
  ],
} satisfies Meta<typeof PlanCard>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Open: Story = {};

/** На странице всех планов: видно, чей план. */
export const WithProject: Story = { args: { projectName: 'mobx-model-ui' } };

/** Человек не из команд проекта: только смотрит. */
export const ReadOnly: Story = { args: { plan: plan(1, 'Вход без пароля', { can_cancel: false }) } };

export const CancelledByButton: Story = {
  args: {
    plan: plan(2, 'Тёмная тема', { state: 'cancelled', cancelled_by: 'bob', can_cancel: false }),
  },
};

/** Чат, откуда пункты, удалён; длинные слова не ломают карточку. */
export const ChatDeleted: Story = {
  args: {
    plan: plan(3, 'Переезд', {
      state: 'done',
      can_cancel: false,
      items: [
        planItem(31, 'Перенести https://very-long-address.example.com/path/to/some/page/that/does/not/fit', {
          chat_id: null,
          done: true,
        }),
      ],
    }),
  },
};
