import type { Meta, StoryObj } from '@storybook/react';
import { ConfirmButton } from '@/components/ui/ConfirmButton';

const meta = {
  title: 'ui/ConfirmButton',
  component: ConfirmButton,
  args: {
    children: 'Удалить',
    dialogTitle: 'Удалить способность?',
    dialogMessage: '«review» будет удалена, но её история сохранится.',
    onConfirm: () => {},
  },
} satisfies Meta<typeof ConfirmButton>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Danger: Story = {};
