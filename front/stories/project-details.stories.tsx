import type { Meta, StoryObj } from '@storybook/react';
import { ProjectDetails } from '@/components/project/ProjectDetails';
import { Project, Team } from '@/models/project';

const teams = [
  new Team({ id: 1, name: 'core', members: [], projects: [] }),
  new Team({ id: 2, name: 'mobile-team', members: [], projects: [] }),
];
const project = new Project({
  id: 13,
  name: 'mobx-model-ui',
  team_ids: [1, 2],
  has_git: true,
  git_path: '/git/13.git',
  external_url: 'git@github.com:Andrey-Omelyanuk/mobx-model-ui.git',
  has_external_key: true,
});
const frozen = new Project({ id: 14, name: 'mobile', team_ids: [2], frozen: true });
const cluster = new Project({ id: 15, name: 'cluster', team_ids: [], has_git: true, is_cluster: true });
const noop = () => {};

/** Настройки проекта. В Storybook ядра нет: ветки, переменные и история
 *  показывают сбой загрузки. */
const meta = {
  title: 'project/ProjectDetails',
  component: ProjectDetails,
  args: { project, teams, tab: 'general', onTab: noop, onChanged: noop, isAdmin: true, canWrite: true },
} satisfies Meta<typeof ProjectDetails>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Admin: Story = {};
export const Participant: Story = { args: { isAdmin: false, canWrite: false } };
export const Frozen: Story = { args: { project: frozen } };
export const Cluster: Story = { args: { project: cluster } };
export const Git: Story = { args: { tab: 'git' } };
export const GitParticipant: Story = { args: { tab: 'git', isAdmin: false, canWrite: false } };
