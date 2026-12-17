import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AgentList, canConfigure } from './AgentList';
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
  a.is_admin = false;
  return a;
}

function user(id: number, name: string, kind = 'human'): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = kind;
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

// alice (2) — человек с выключенной заменой, coder (4) — бот с агентом,
// helper (7) — бот без агента; bob (3) — админ без агента, carol (6) —
// участница без агента.
const agents = [agent(1, 4, 'coder', true), agent(2, 2, 'alice', false)];
const users = [
  user(2, 'alice'),
  user(3, 'bob'),
  user(4, 'coder', 'bot'),
  user(6, 'carol'),
  user(7, 'helper', 'bot'),
];

const list = (meId: number, isAdmin: boolean) =>
  render(
    <AgentList
      agents={agents}
      users={users}
      selectedId={null}
      onSelect={() => {}}
      onChanged={() => {}}
      isAdmin={isAdmin}
      meId={meId}
    />,
  );

const bindOptions = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('select[aria-label="agents.newAgentUser"] option')).map(
    (o) => o.textContent,
  );

const buttons = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('button')).map((b) => b.textContent);

describe('agents page', () => {
  it('shows agents with user, state and settings', () => {
    const { container, root } = list(3, false);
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

  it('пользователь привязывает агента к себе, но не к другому пользователю', () => {
    const asCarol = list(6, false);
    // Только себе: ни людям, ни ботам.
    expect(bindOptions(asCarol.container)).toEqual(['agents.newAgentUser', 'agents.forMe']);
    act(() => asCarol.root.unmount());

    // У alice агент уже есть — привязывать некому, формы нет.
    const asAlice = list(2, false);
    expect(asAlice.container.querySelector('select')).toBeNull();
    act(() => asAlice.root.unmount());
  });

  it('админ привязывает агента к боту, а к человеку — нет', () => {
    const asAdmin = list(3, true);
    // Себе (он тоже человек) и боту без агента; carol — человек, её нет.
    expect(bindOptions(asAdmin.container)).toEqual([
      'agents.newAgentUser',
      'agents.forMe',
      '@helper',
    ]);
    act(() => asAdmin.root.unmount());
  });

  it('пользователь меняет настройки своего агента, чужого — нет; админ — агента бота, а человека — нет', () => {
    expect(canConfigure(2, users, false, 2)).toBe(true); // alice — свой
    expect(canConfigure(4, users, false, 2)).toBe(false); // alice — бот
    expect(canConfigure(2, users, false, 3)).toBe(false); // bob — чужой
    expect(canConfigure(4, users, true, 3)).toBe(true); // админ — бот
    expect(canConfigure(2, users, true, 3)).toBe(false); // админ — человек

    const props = { agent: agents[1], users, skills, connections: [], mcpServers: [], onSaved: () => {} };
    const viewer = render(<AgentEditor {...props} canEdit={false} />);
    expect(viewer.container.querySelector('fieldset')?.disabled).toBe(true);
    expect(viewer.container.textContent).not.toContain('agents.save');
    // Настройки видны и при просмотре.
    expect((viewer.container.querySelector('textarea') as HTMLTextAreaElement).value).toBe('Правила alice');
    expect(
      (viewer.container.querySelector('input[aria-label="skill review"]') as HTMLInputElement).checked,
    ).toBe(true);
    act(() => viewer.root.unmount());

    const owner = render(<AgentEditor {...props} canEdit />);
    expect(owner.container.querySelector('fieldset')?.disabled).toBe(false);
    expect(owner.container.textContent).toContain('agents.save');
    // Пользователя агента не перевыбрать: выбор — только подключение к LLM.
    expect(owner.container.querySelectorAll('select').length).toBe(1);
    act(() => owner.root.unmount());
  });

  it('админ выключает агента любого пользователя, включает — только агента бота', () => {
    const disabledBot = agent(3, 7, 'helper', false);
    const enabledHuman = agent(4, 6, 'carol', true);
    const { container, root } = render(
      <AgentList
        agents={[...agents, disabledBot, enabledHuman]}
        users={users}
        selectedId={null}
        onSelect={() => {}}
        onChanged={() => {}}
        isAdmin
        meId={3}
      />,
    );
    // Включённые (бот coder, человек carol) — «выключить»; выключенный бот
    // helper — «включить»; выключенная замена alice — без кнопки: «включить»
    // одна, у helper.
    expect(buttons(container).filter((b) => b === 'agents.turnOff').length).toBe(2);
    expect(buttons(container).filter((b) => b === 'agents.turnOn').length).toBe(1);
    act(() => root.unmount());
  });

  it('пользователь сам включает и выключает своего агента, чужого — нет', () => {
    const asAlice = list(2, false);
    expect(buttons(asAlice.container)).toEqual(['agents.turnOn']);
    act(() => asAlice.root.unmount());
    const asCarol = list(6, false);
    expect(buttons(asCarol.container)).toEqual(['agents.bind']);
    act(() => asCarol.root.unmount());
  });

  it('человек-админ назначает агента-админом', () => {
    const adminAgent = agent(9, 7, 'helper', true);
    adminAgent.is_admin = true;
    const { container, root } = render(
      <AgentList
        agents={[adminAgent]}
        users={users}
        selectedId={null}
        onSelect={() => {}}
        onChanged={() => {}}
        isAdmin
        meId={3}
      />,
    );
    expect(container.textContent).toContain('agents.adminBadge');
    expect(buttons(container)).toContain('agents.removeAdmin');
    act(() => root.unmount());
  });

  it('агента не удалить ни админу, ни пользователю', () => {
    for (const canEdit of [true, false]) {
      const { container, root } = render(
        <AgentEditor agent={agents[0]} users={users} skills={skills} connections={[]} mcpServers={[]}
          onSaved={() => {}} canEdit={canEdit} />,
      );
      expect(container.textContent).not.toContain('agents.delete');
      act(() => root.unmount());
    }
  });
});
