import type { Meta, StoryObj } from '@storybook/react';
import { ProjectEnv } from '@/components/project/ProjectEnv';

/** Переменные и секреты проекта: в Storybook ядра нет — вместо
 *  списка — сбой загрузки с повтором. */
const meta = {
  title: 'project/ProjectEnv',
  component: ProjectEnv,
  args: { projectId: 1, canSetVariables: true, canSetSecrets: true, isAdmin: true },
} satisfies Meta<typeof ProjectEnv>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Admin: Story = {};
export const TeamMember: Story = { args: { canSetSecrets: false, isAdmin: false } };
export const Participant: Story = { args: { canSetVariables: false, canSetSecrets: false, isAdmin: false } };
