import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AgentList } from './AgentList';
import { AgentEditor } from './AgentEditor';
import { Agent, type CatalogItem } from '@/models/project';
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

const skills: CatalogItem[] = [{ id: 1, name: 'review', content: 'чеклист', deleted: false }];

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

  it('switch is offered to the agent user and the admin, not to others', () => {
    const asAlice = render(
      <AgentList agents={agents} users={users} selectedId={null} onSelect={() => {}}
        onChanged={() => {}} isAdmin={false} meId={2} />,
    );
    // alice включает свою замену, чужого агента (coder) — нет.
    const aliceButtons = Array.from(asAlice.container.querySelectorAll('button')).map((b) => b.textContent);
    expect(aliceButtons).toEqual(['agents.turnOn']);
    act(() => asAlice.root.unmount());

    const asBob = render(
      <AgentList agents={agents} users={users} selectedId={null} onSelect={() => {}}
        onChanged={() => {}} isAdmin={false} meId={3} />,
    );
    expect(asBob.container.querySelectorAll('button').length).toBe(0);
    // Привязать агента участник не может: формы привязки нет.
    expect(asBob.container.querySelector('select')).toBeNull();
    act(() => asBob.root.unmount());

    const asAdmin = render(
      <AgentList agents={agents} users={users} selectedId={null} onSelect={() => {}}
        onChanged={() => {}} isAdmin meId={9} />,
    );
    const adminButtons = Array.from(asAdmin.container.querySelectorAll('button')).map((b) => b.textContent);
    expect(adminButtons).toContain('agents.turnOff');
    expect(adminButtons).toContain('agents.turnOn');
    // Привязка — к пользователю без агента: только bob.
    const free = Array.from(
      asAdmin.container.querySelectorAll('select[aria-label="agents.newAgentUser"] option'),
    ).map((o) => o.textContent);
    expect(free).toEqual(['agents.newAgentUser', '@bob']);
    act(() => asAdmin.root.unmount());
  });

  it('only the admin edits agent settings', () => {
    const props = {
      agent: agents[0],
      users,
      agents,
      skills,
      connections: [],
      mcpServers: [],
      onSaved: () => {},
    };
    const viewer = render(<AgentEditor {...props} canEdit={false} />);
    expect(viewer.container.querySelector('fieldset')?.disabled).toBe(true);
    expect(viewer.container.textContent).not.toContain('agents.save');
    // Настройки видны и при просмотре.
    expect(
      (viewer.container.querySelector('textarea') as HTMLTextAreaElement).value,
    ).toBe('Правила coder');
    expect(
      (viewer.container.querySelector('input[aria-label="skill review"]') as HTMLInputElement).checked,
    ).toBe(true);
    act(() => viewer.root.unmount());

    const admin = render(<AgentEditor {...props} canEdit />);
    expect(admin.container.querySelector('fieldset')?.disabled).toBe(false);
    expect(admin.container.textContent).toContain('agents.save');
    act(() => admin.root.unmount());
  });
});
