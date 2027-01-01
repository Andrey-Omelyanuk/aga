import type { Meta, StoryObj } from '@storybook/react';
import { MemoryRouter } from 'react-router-dom';
import { StartScreen } from '@/components/project/StartScreen';
import { Team } from '@/models/project';

const core = new Team({ id: 1, name: 'core', members: [], projects: [] });

const meta = {
  title: 'project/StartScreen',
  component: StartScreen,
  decorators: [
    (Story) => (
      <MemoryRouter>
        <Story />
      </MemoryRouter>
    ),
  ],
  args: { isAdmin: false, createTeams: [], onCreated: () => {} },
} satisfies Meta<typeof StartScreen>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Админ только что созданной aga. */
export const AdminFirstRun: Story = { args: { isAdmin: true, settings: 'settings' } };
/** Админ: осталось создать проект. */
export const AdminAlmostDone: Story = {
  args: { isAdmin: true, createTeams: [core], done: { llm: true, bot: true, team: true } },
};
export const TeamMember: Story = { args: { createTeams: [core] } };
export const NoTeam: Story = {};
