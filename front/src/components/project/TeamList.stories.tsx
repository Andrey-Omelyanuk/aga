import type { Meta, StoryObj } from '@storybook/react';
import { TeamList } from './TeamList';
import { storyTeams } from './fixtures.stories-data';

const meta = {
  title: 'project/TeamList',
  component: TeamList,
  args: { teams: storyTeams, selectedId: 1, onSelect: () => {}, onChanged: () => {}, canCreate: true },
} satisfies Meta<typeof TeamList>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Админ: форма создания команды над списком. */
export const Teams: Story = {};

/** Участник: команды без формы создания. */
export const Participant: Story = { args: { canCreate: false } };

export const Empty: Story = { args: { teams: [], selectedId: null } };
