import type { Meta, StoryObj } from '@storybook/react';
import { AgentList } from './AgentList';
import { storyAgents, storyUsers } from './fixtures.stories-data';

const meta = {
  title: 'project/AgentList',
  component: AgentList,
  args: {
    agents: storyAgents,
    users: storyUsers,
    selectedId: 1,
    onSelect: () => {},
    onChanged: () => {},
    isAdmin: true,
    meId: 3,
  },
} satisfies Meta<typeof AgentList>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Админ: привязка агента к пользователю без агента и выключатель у всех. */
export const Admin: Story = {};

/** alice: выключатель только у её агента-замены. */
export const OwnAgentUser: Story = { args: { isAdmin: false, meId: 2 } };
