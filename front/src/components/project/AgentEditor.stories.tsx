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
    skills: storySkills,
    connections: storyConnections,
    mcpServers: storyMcpServers,
    canEdit: true,
    onSaved: () => {},
  },
} satisfies Meta<typeof AgentEditor>;

export default meta;
type Story = StoryObj<typeof meta>;

/** Агент бота у админа (или свой агент у пользователя): настройки правятся. */
export const Editable: Story = {};

/** Чужой агент: настройки только для просмотра. */
export const ReadOnly: Story = { args: { canEdit: false } };
