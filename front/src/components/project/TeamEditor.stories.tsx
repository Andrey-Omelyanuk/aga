import type { Meta, StoryObj } from '@storybook/react';
import { TeamEditor } from './TeamEditor';
import { storyTeamHistory, storyTeams, storyUsers } from './fixtures.stories-data';

const meta = {
  title: 'project/TeamEditor',
  component: TeamEditor,
  args: {
    team: storyTeams[0],
    users: storyUsers,
    canManage: true,
    onChanged: () => {},
    loadHistory: async () => storyTeamHistory,
  },
} satisfies Meta<typeof TeamEditor>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Глобальный админ: добавление и удаление членов; ниже — история состава. */
export const Admin: Story = {};

/** Участник: состав и история только для просмотра. */
export const Participant: Story = { args: { canManage: false } };
