import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { User } from '@/models/core';
import { Agent, Llm, McpServer, Skill } from '@/models/project';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function mkUser(id: number, name: string, kind: string): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = kind;
  u.active = true;
  return u;
}

const users = [
  mkUser(2, 'alice', 'human'),
  mkUser(4, 'coder', 'bot'),
];
const agents = [{ id: 1, user_id: 4, user_name: 'coder', description: 'Правила бота', tools: [], max_iterations: 5, llm_id: null, skills: ['review'], mcp: [], enabled: true }] as unknown as Agent[];
const skills = [{ id: 1, name: 'review', content: 'чеклист', deleted: false }] as Skill[];
const connections = [{ id: 1, name: 'ollama-local' }] as Llm[];
const mcpServers = [{ id: 1, name: 'gh', transport: 'http' }] as McpServer[];

const query = (items: unknown[]) => [{ items, shadowLoad: vi.fn() }, Promise.resolve(true)];

vi.mock('@/utils/mobx', () => ({
  useQuery: (Model: unknown) => {
    if (Model === User) return query(users);
    if (Model === Agent) return query(agents);
    if (Model === Skill) return query(skills);
    if (Model === Llm) return query(connections);
    return query(mcpServers);
  },
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/services/me', () => ({ default: { is_admin: true } }));

import ConfigUsersPage from './configUsers';

describe('ConfigUsersPage', () => {
  it('список пользователей слева, по клику — детали бота с настройками его агента', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(<ConfigUsersPage />);
    });
    expect(container.querySelectorAll('[data-testid="user"]').length).toBe(2);
    expect(container.textContent).toContain('users.selectUser');

    const bot = Array.from(container.querySelectorAll<HTMLButtonElement>('[data-testid="user"]')).find(
      (b) => b.textContent?.includes('coder'),
    )!;
    await act(async () => {
      bot.click();
    });
    const details = container.querySelector('[data-testid="user-details-4"]');
    expect(details).not.toBeNull();
    expect(details?.textContent).toContain('users.botAgent');
    expect(details?.textContent).toContain('agents.on');
    expect(
      details?.querySelector<HTMLTextAreaElement>('textarea[aria-label="agents.rulesPlaceholder"]')
        ?.value,
    ).toBe('Правила бота');
    expect(
      details?.querySelector<HTMLInputElement>('input[aria-label="skill review"]')?.checked,
    ).toBe(true);
    act(() => root.unmount());
  });
});
