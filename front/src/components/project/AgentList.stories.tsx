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

/** Админ (bob): привязка агента к себе или к боту без агента; выключает
 *  любого, включает — агентов ботов. */
export const Admin: Story = {};

/** alice: выключатель только у её агента-замены. */
export const OwnAgentUser: Story = { args: { isAdmin: false, meId: 2 } };
