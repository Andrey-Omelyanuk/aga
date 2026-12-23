import type { Meta, StoryObj } from '@storybook/react';
import { ProjectList } from '@/components/project/ProjectList';
import { Project, Team } from '@/models/project';

const teams = [
  new Team({ id: 1, name: 'core', members: [], projects: [] }),
  new Team({ id: 2, name: 'mobile-team', members: [], projects: [] }),
];
const projects = [
  new Project({ id: 1, name: 'backend', team_id: 1 }),
  new Project({ id: 2, name: 'mobile', team_id: 2, frozen: true }),
  new Project({ id: 3, name: 'mobx-model-ui', team_id: 1 }),
];
const noop = () => {};

const meta = {
  title: 'project/ProjectList',
  component: ProjectList,
  args: {
    projects,
    teams,
    createTeams: teams,
    selectedId: 1,
    onSelect: noop,
    onCreated: noop,
    className: 'h-96 w-64',
  },
} satisfies Meta<typeof ProjectList>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Default: Story = {};
/** Единственная команда подставляется сама. */
export const OneTeam: Story = { args: { createTeams: [teams[0]] } };
/** Участник ни в одной команде: вместо формы — подсказка. */
export const NoTeam: Story = { args: { createTeams: [] } };
export const Empty: Story = { args: { projects: [] } };
