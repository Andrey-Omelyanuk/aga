import type { Meta, StoryObj } from '@storybook/react';
import { TeamList } from './TeamList';
import { storyTeams } from './fixtures.stories-data';

const meta = {
  title: 'project/TeamList',
  component: TeamList,
  args: { teams: storyTeams, selectedId: 1, onSelect: () => {}, onChanged: () => {} },
} satisfies Meta<typeof TeamList>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Teams: Story = {};

export const Empty: Story = { args: { teams: [], selectedId: null } };
