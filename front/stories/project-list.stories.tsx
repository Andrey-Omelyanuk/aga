import type { Meta, StoryObj } from '@storybook/react';
import { ProjectList } from '@/components/project/ProjectList';
import { Project, Team } from '@/models/project';

const teams = [new Team({ id: 1, name: 'core', members: [], projects: [] })];
const projects = [
  new Project({ id: 1, name: 'backend', team_id: 1, has_git: true, git_path: '/git/1.git' }),
  new Project({ id: 2, name: 'mobile', team_id: 1, has_git: false }),
  new Project({
    id: 3,
    name: 'mobx-model-ui',
    team_id: 1,
    has_git: true,
    git_path: '/git/3.git',
    external_url: 'git@github.com:Andrey-Omelyanuk/mobx-model-ui.git',
    has_external_key: true,
  }),
];

const meta = {
  title: 'project/ProjectList',
  component: ProjectList,
  args: { projects, teams },
} satisfies Meta<typeof ProjectList>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Админ: заводит git, задаёт внешний репозиторий, отправляет и подтягивает. */
export const Admin: Story = { args: { canManageGit: true, canChangeTeam: () => true } };

/** Участник: только просмотр. */
export const Participant: Story = {};
