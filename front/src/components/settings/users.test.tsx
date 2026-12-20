import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { UserDetails, UserList } from './PersonnelPanel';
import { User } from '@/models/core';
import { Agent, type CatalogItem, type Llm, type McpServer } from '@/models/project';
import http from '@/services/http';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('@/services/http', () => ({
  default: {
    get: vi.fn(),
    post: vi.fn(async () => ({ data: {} })),
    patch: vi.fn(async () => ({ data: {} })),
  },
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false, user: null } }));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

beforeEach(() => {
  vi.clearAllMocks();
});

function user(id: number, name: string, kind: string, active = true): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = kind;
  u.active = active;
  return u;
}

function agent(id: number, userId: number, userName: string, enabled = true): Agent {
  const a = new Agent();
  a.id = id;
  a.user_id = userId;
  a.user_name = userName;
  a.description = 'Правила бота';
  a.tools = ['git'];
  a.max_iterations = 5;
  a.llm_id = null;
  a.skills = ['review'];
  a.mcp = ['gh'];
  a.enabled = enabled;
  a.is_admin = false;
  return a;
}

const users = [user(2, 'alice', 'human'), user(4, 'coder', 'bot'), user(6, 'carol', 'human', false)];
const botAgent = agent(1, 4, 'coder');
const aliceAgentDisabled = agent(2, 2, 'alice', false);
const aliceAgentEnabled = agent(3, 2, 'alice', true);

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(node));
  return { container, root };
}

function setInput(input: HTMLInputElement, value: string) {
  act(() => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
    setter.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const buttonTexts = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('button')).map((b) => b.textContent);

const findButton = (container: HTMLElement, text: string) => {
  const button = Array.from(container.querySelectorAll('button')).find(
    (b) => b.textContent?.trim() === text,
  );
  expect(button, `button ${text}`).toBeDefined();
  return button!;
};

describe('users list', () => {
  it('shows people and bots: the bot is marked, the deactivated one too; click selects', () => {
    const onSelect = vi.fn();
    const { container, root } = render(
      <UserList
        users={users}
        selectedId={null}
        onSelect={onSelect}
        isAdmin={false}
        onChanged={() => {}}
      />,
    );
    const cards = Array.from(container.querySelectorAll('[data-testid="user"]'));
    expect(cards.length).toBe(3);
    expect(cards[1].querySelector('[data-testid="bot-icon"]')).not.toBeNull();
    expect(cards[0].querySelector('[data-testid="bot-icon"]')).toBeNull();
    expect(cards[2].textContent).toContain('users.inactive');
    act(() => cards[1].dispatchEvent(new MouseEvent('click', { bubbles: true })));
    expect(onSelect).toHaveBeenCalledWith(4);
    act(() => root.unmount());
  });

  it('админ создаёт бота', async () => {
    const onChanged = vi.fn();
    const { container, root } = render(
      <UserList
        users={users}
        selectedId={null}
        onSelect={() => {}}
        isAdmin
        onChanged={onChanged}
      />,
    );
    const input = container.querySelector<HTMLInputElement>('input[aria-label="users.newBotName"]')!;
    setInput(input, 'helper');
    await act(async () => findButton(container, 'users.createBot').click());
    expect(http.post).toHaveBeenCalledWith('/users', { name: 'helper' });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('участник бота не создаёт и пользователя не деактивирует', () => {
    const { container, root } = render(
      <UserList
        users={users}
        selectedId={null}
        onSelect={() => {}}
        isAdmin={false}
        onChanged={() => {}}
      />,
    );
    expect(container.querySelector('input')).toBeNull();
    const labels = buttonTexts(container);
    expect(labels).not.toContain('users.createUser');
    expect(labels).not.toContain('users.createBot');
    expect(labels).not.toContain('users.deactivate');
    expect(labels).not.toContain('users.activate');
    act(() => root.unmount());
  });
});

describe('user details', () => {
  const skills: CatalogItem[] = [{ id: 1, name: 'review', content: 'чеклист', deleted: false }];
  const connections = [{ id: 1, name: 'ollama-local' }] as Llm[];
  const mcpServers = [{ id: 1, name: 'gh', transport: 'http' }] as McpServer[];

  it('админ деактивирует и активирует пользователя', async () => {
    const onChanged = vi.fn();
    const { container, root } = render(
      <UserDetails
        user={users[0]}
        agent={null}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin
        meId={3}
        onChanged={onChanged}
      />,
    );
    expect(container.textContent).not.toContain('users.botAgent');
    await act(async () => findButton(container, 'users.deactivate').click());
    expect(http.post).toHaveBeenCalledWith('/users/2/active', { active: false });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('бот: в деталях настраивается агент (скиллы, описание, инструменты) и выключается', async () => {
    const onChanged = vi.fn();
    const bot = users[1];
    const { container, root } = render(
      <UserDetails
        user={bot}
        agent={botAgent}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin
        meId={3}
        onChanged={onChanged}
      />,
    );
    const text = container.textContent ?? '';
    expect(text).toContain('users.botAgent');
    expect(text).toContain('agents.on');
    expect(text).toContain('Правила бота');
    expect(container.querySelector<HTMLInputElement>('input[aria-label="skill review"]')?.checked).toBe(
      true,
    );
    expect(container.querySelector<HTMLInputElement>('input[aria-label="MCP gh"]')?.checked).toBe(
      true,
    );
    expect(
      container.querySelector<HTMLTextAreaElement>('textarea[aria-label="agents.rulesPlaceholder"]')
        ?.value,
    ).toBe('Правила бота');

    await act(async () => findButton(container, 'agents.turnOff').click());
    expect(http.post).toHaveBeenCalledWith('/agents/1/enabled', { enabled: false });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('бот без агента: админ привязывает агента', async () => {
    const onChanged = vi.fn();
    const bot = user(7, 'helper', 'bot');
    const { container, root } = render(
      <UserDetails
        user={bot}
        agent={null}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin
        meId={3}
        onChanged={onChanged}
      />,
    );
    expect(container.textContent).toContain('users.noAgent');
    await act(async () => findButton(container, 'users.bindAgent').click());
    expect(http.post).toHaveBeenCalledWith('/agents', {
      user_id: 7,
      description: '',
      tools: [],
      max_iterations: 3,
      llm_id: null,
      skills: [],
      mcp: [],
      enabled: true,
    });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('участник видит настройки бота только для просмотра, без выключателей', () => {
    const bot = users[1];
    const { container, root } = render(
      <UserDetails
        user={bot}
        agent={botAgent}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin={false}
        meId={2}
        onChanged={() => {}}
      />,
    );
    const labels = buttonTexts(container);
    expect(labels).not.toContain('agents.turnOff');
    expect(labels).not.toContain('agents.turnOn');
    expect(labels).not.toContain('agents.makeAdmin');
    expect(labels).not.toContain('users.deactivate');
    expect(labels).not.toContain('agents.save');
    expect(container.querySelector('fieldset')?.disabled).toBe(true);
    act(() => root.unmount());
  });

  it('человек привязывает и настраивает своего агента сам, без админа', async () => {
    const onChanged = vi.fn();
    const alice = users[0];
    const none = render(
      <UserDetails
        user={alice}
        agent={null}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin={false}
        meId={2}
        onChanged={onChanged}
      />,
    );
    expect(none.container.textContent).toContain('users.agent');
    await act(async () => findButton(none.container, 'users.bindAgent').click());
    expect(http.post).toHaveBeenCalledWith('/agents', {
      user_id: 2,
      description: '',
      tools: [],
      max_iterations: 3,
      llm_id: null,
      skills: [],
      mcp: [],
      enabled: true,
    });
    act(() => none.root.unmount());

    const own = render(
      <UserDetails
        user={alice}
        agent={aliceAgentDisabled}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin={false}
        meId={2}
        onChanged={onChanged}
      />,
    );
    expect(own.container.querySelector('fieldset')?.disabled).toBe(false);
    expect(buttonTexts(own.container)).toContain('agents.save');
    expect(buttonTexts(own.container)).toContain('agents.turnOn');
    expect(buttonTexts(own.container)).not.toContain('agents.makeAdmin');
    act(() => own.root.unmount());
  });

  it('админ выключает агента человека, но не включает и не настраивает', () => {
    const alice = users[0];
    const enabled = render(
      <UserDetails
        user={alice}
        agent={aliceAgentEnabled}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin
        meId={3}
        onChanged={() => {}}
      />,
    );
    expect(buttonTexts(enabled.container)).toContain('agents.turnOff');
    expect(buttonTexts(enabled.container)).not.toContain('agents.save');
    expect(enabled.container.querySelector('fieldset')?.disabled).toBe(true);
    act(() => enabled.root.unmount());

    const disabled = render(
      <UserDetails
        user={alice}
        agent={aliceAgentDisabled}
        skills={skills}
        connections={connections}
        mcpServers={mcpServers}
        isAdmin
        meId={3}
        onChanged={() => {}}
      />,
    );
    expect(buttonTexts(disabled.container)).not.toContain('agents.turnOn');
    expect(buttonTexts(disabled.container)).not.toContain('agents.turnOff');
    expect(disabled.container.textContent).toContain('agents.off');
    act(() => disabled.root.unmount());
  });
});
