import type { Meta, StoryObj } from '@storybook/react';
import { TeamEditor } from './TeamEditor';
import { storyTeams, storyUsers } from './fixtures.stories-data';

const meta = {
  title: 'project/TeamEditor',
  component: TeamEditor,
  args: { team: storyTeams[0], users: storyUsers, canManage: true, onChanged: () => {} },
} satisfies Meta<typeof TeamEditor>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Админ команды: роли выбором, добавление и удаление членов. */
export const TeamAdmin: Story = {};

/** Участник: состав только для просмотра. */
export const Member: Story = { args: { canManage: false } };
