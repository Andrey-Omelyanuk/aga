import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { UserList } from './PersonnelPanel';
import { User } from '@/models/core';
import http from '@/services/http';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(async () => ({ data: {} })) },
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false, user: null } }));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

function user(id: number, name: string, kind: string, active = true): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = kind;
  u.active = active;
  return u;
}

const users = [user(2, 'alice', 'human'), user(4, 'coder', 'bot'), user(6, 'carol', 'human', false)];

function render(isAdmin: boolean, onChanged = vi.fn()) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(<UserList users={users} isAdmin={isAdmin} onChanged={onChanged} />));
  return { container, root, onChanged };
}

const buttons = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('button')).map((b) => b.textContent);

describe('users page', () => {
  it('shows people and bots: the bot is marked, the deactivated one too', () => {
    const { container, root } = render(false);
    const cards = Array.from(container.querySelectorAll('[data-testid="user"]'));
    expect(cards.length).toBe(3);
    expect(cards[1].querySelector('[data-testid="bot-icon"]')).not.toBeNull();
    expect(cards[0].querySelector('[data-testid="bot-icon"]')).toBeNull();
    expect(cards[2].textContent).toContain('users.inactive');
    act(() => root.unmount());
  });

  it('админ создаёт бота', async () => {
    const { container, root, onChanged } = render(true);
    const input = container.querySelector<HTMLInputElement>('input[aria-label="users.newBotName"]')!;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      setter.call(input, 'helper');
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const create = Array.from(container.querySelectorAll('button')).find(
      (b) => b.textContent === 'users.createBot',
    )!;
    await act(async () => create.click());
    expect(http.post).toHaveBeenCalledWith('/users', { name: 'helper' });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('участник бота не создаёт и пользователя не деактивирует', () => {
    const { container, root } = render(false);
    expect(container.querySelector('input')).toBeNull();
    expect(buttons(container)).toEqual([]);
    act(() => root.unmount());
  });

  it('админ деактивирует пользователя и активирует снова', async () => {
    const { container, root } = render(true);
    expect(buttons(container)).toEqual([
      'users.createUser',
      'users.createBot',
      'users.deactivate',
      'users.deactivate',
      'users.activate',
    ]);
    const deactivate = Array.from(container.querySelectorAll('button')).find(
      (b) => b.textContent === 'users.deactivate',
    )!;
    await act(async () => deactivate.click());
    expect(http.post).toHaveBeenCalledWith('/users/2/active', { active: false });
    act(() => root.unmount());
  });
});
