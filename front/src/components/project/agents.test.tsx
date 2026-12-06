import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AgentList } from './AgentList';
import { Agent } from '@/models/project';
import { User } from '@/models/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function agent(id: number, userId: number, userName: string, enabled: boolean): Agent {
  const a = new Agent();
  a.id = id;
  a.user_id = userId;
  a.user_name = userName;
  a.description = `Правила ${userName}`;
  a.tools = ['git', 'make'];
  a.max_iterations = 5;
  a.llm_id = null;
  a.skills = ['review'];
  a.mcp = [];
  a.enabled = enabled;
  return a;
}

function user(id: number, name: string): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = 'human';
  return u;
}

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(node));
  return { container, root };
}

describe('agents page', () => {
  const agents = [agent(1, 4, 'coder', true), agent(2, 2, 'alice', false)];
  const users = [user(2, 'alice'), user(3, 'bob'), user(4, 'coder')];

  it('shows agents with user, state and settings', () => {
    const { container, root } = render(
      <AgentList
        agents={agents}
        users={users}
        selectedId={null}
        onSelect={() => {}}
        onChanged={() => {}}
        isAdmin={false}
        meId={3}
      />,
    );
    const text = container.textContent ?? '';
    expect(text).toContain('@coder');
    expect(text).toContain('@alice');
    // Состояние: включён / выключен.
    expect(text).toContain('agents.on');
    expect(text).toContain('agents.off');
    // Настройки кратко: правила, инструменты, скиллы.
    expect(text).toContain('Правила coder');
    expect(text).toContain('git, make');
    expect(text).toContain('review');
    act(() => root.unmount());
  });
});
