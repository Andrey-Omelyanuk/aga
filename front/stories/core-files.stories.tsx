import type { Meta, StoryObj } from '@storybook/react';
import { CoreFiles } from '@/components/files/CoreFiles';

/** Файлы ядра одной области: в Storybook ядра нет — список пустой. */
const meta = {
  title: 'files/CoreFiles',
  component: CoreFiles,
  args: { area: 'project', owner: 1, canWrite: true },
} satisfies Meta<typeof CoreFiles>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Writable: Story = {};
export const ReadOnly: Story = { args: { canWrite: false } };
