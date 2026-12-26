import type { Meta, StoryObj } from '@storybook/react';
import { TechDetails } from '@/components/core/TechDetails';

/** Ветки и станции для участника: свёрнуты, но доступны. */
const meta = {
  title: 'core/TechDetails',
  component: TechDetails,
  args: { children: <code>shop-demo ws-1:3001</code> },
} satisfies Meta<typeof TechDetails>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Collapsed: Story = {};
