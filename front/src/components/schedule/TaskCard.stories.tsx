import type { Meta, StoryObj } from '@storybook/react';
import { scheduledTask } from './fixtures';
import { TaskCard } from './TaskCard';

const meta = {
  title: 'schedule/TaskCard',
  component: TaskCard,
  args: {
    task: scheduledTask(1, 'Проверка сайта'),
    canCancel: true,
    onOpenThread: () => {},
    onChanged: () => {},
  },
  decorators: [
    (Story) => (
      <div className="max-w-[320px]">
        <Story />
      </div>
    ),
  ],
} satisfies Meta<typeof TaskCard>;

export default meta;
type Story = StoryObj<typeof meta>;

export const EveryHour: Story = {};

export const Workdays: Story = {
  args: { task: scheduledTask(1, 'Сводка за день', { every: 'mon,tue,wed,thu,fri' }) },
};

export const Once: Story = { args: { task: scheduledTask(1, 'Напомнить о релизе', { every: null }) } };

/** Бот прямо сейчас работает по задаче. */
export const Running: Story = { args: { task: scheduledTask(1, 'Проверка сайта', { running: true }) } };

/** Попросивший вышел из чата. */
export const Blocked: Story = {
  args: { task: scheduledTask(1, 'Проверка сайта', { blocked: 'asker_gone' }) },
};

/** Время разовой прошло, пока чат лежал в архиве. */
export const Missed: Story = {
  args: { task: scheduledTask(1, 'Напомнить о релизе', { every: null, next_at: null, missed: true }) },
};

/** Человек в чате не пишет: только смотрит. */
export const ReadOnly: Story = { args: { canCancel: false } };
