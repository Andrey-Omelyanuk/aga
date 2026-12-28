import type { Meta, StoryObj } from '@storybook/react';
import { MemoryRouter } from 'react-router-dom';
import { plan } from './fixtures';
import { PlansPanel } from './PlansPanel';

const noop = () => {};

const meta = {
  title: 'plan/PlansPanel',
  component: PlansPanel,
  args: {
    plans: {
      data: [
        plan(1, 'Вход без пароля'),
        plan(2, 'Тёмная тема', { state: 'cancelled', cancelled_by: 'bob', can_cancel: false }),
        plan(3, 'Переезд', { state: 'done', can_cancel: false }),
      ],
      failed: false,
    },
    open: true,
    onClose: noop,
    onChanged: noop,
  },
  decorators: [
    (Story) => (
      <MemoryRouter>
        <div className="relative flex h-[640px] justify-end">
          <Story />
        </div>
      </MemoryRouter>
    ),
  ],
} satisfies Meta<typeof PlansPanel>;

export default meta;
type Story = StoryObj<typeof meta>;

export const WithPlans: Story = {};

/** Планов в чате ещё не было. */
export const Empty: Story = { args: { plans: { data: [], failed: false } } };

export const Failed: Story = { args: { plans: { data: null, failed: true } } };
