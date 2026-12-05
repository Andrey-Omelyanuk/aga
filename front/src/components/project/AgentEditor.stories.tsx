import type { Meta, StoryObj } from '@storybook/react';
import { AgentEditor } from './AgentEditor';
import {
  storyAgents,
  storyConnections,
  storyMcpServers,
  storySkills,
  storyUsers,
} from './fixtures.stories-data';

const meta = {
  title: 'project/AgentEditor',
  component: AgentEditor,
  args: {
    agent: storyAgents[0],
    users: storyUsers,
    agents: storyAgents,
    skills: storySkills,
    connections: storyConnections,
    mcpServers: storyMcpServers,
    canEdit: true,
    onSaved: () => {},
  },
} satisfies Meta<typeof AgentEditor>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Editable: Story = {};

/** Участник: настройки только для просмотра. */
export const ReadOnly: Story = { args: { canEdit: false } };
