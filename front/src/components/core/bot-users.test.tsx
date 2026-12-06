import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot, type Root } from 'react-dom/client';
import { MessageList } from '@/components/chat/MessageList';
import { TeamList } from '@/components/project/TeamList';
import { WorkstationCard } from '@/components/workstation/WorkstationCard';
import { BotLoginWarning } from './BotLoginWarning';
import type { Chat } from '@/models/chat';
import { Team } from '@/models/project';
import { Workstation } from '@/models/workstation';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Текущий пользователь: тест подставляет человека или вход под ботом.
const meState = vi.hoisted(() => ({
  user: null as { id: number; name: string; kind: string; is_super_user: boolean } | null,
  anonymous: false,
  is_admin: false,
}));
vi.mock('@/services/me', () => ({ default: meState }));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

beforeEach(() => {
  meState.user = { id: 1, name: 'alice', kind: 'human', is_super_user: false };
  meState.anonymous = false;
  Workstation.getModelDescriptor().cache.clear();
});

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(<MemoryRouter>{node}</MemoryRouter>));
  return { container, root };
}

/** Иконки бота рядом с именем `name` внутри `el`. */
function botIconsNear(el: Element, name: string): number {
  return Array.from(el.querySelectorAll('[data-testid="bot-icon"]')).filter((icon) =>
    icon.parentElement?.textContent?.includes(name),
  ).length;
}

/** Чат: bob спрашивает, бот coder и агент-замена alice отвечают. */
function chat(): Chat {
  return {
    id: 7,
    participants: [
      { id: 1, name: 'alice', kind: 'human' },
      { id: 2, name: 'bob', kind: 'human' },
      { id: 4, name: 'coder', kind: 'bot' },
    ],
    messages: [
      { id: 1, body: '@coder @alice глянете?', author_id: 2, created_at: '2026-12-06T10:00:00Z', origin: 'user' },
      { id: 2, body: 'Гляну', author_id: 4, created_at: '2026-12-06T10:00:10Z', origin: 'agent' },
      // Агент alice отвечает от её имени, пока её нет: она не бот.
      { id: 3, body: 'Её нет, отвечу я', author_id: 1, created_at: '2026-12-06T10:00:20Z', origin: 'agent' },
    ],
    threads: [],
  } as unknown as Chat;
}

describe('bot users in the interface', () => {
  it('имя бота в интерфейсе помечено значком бота', () => {
    // Автор сообщения в чате.
    const messages = render(<MessageList chat={chat()} />);
    const reply = messages.container.querySelector('[data-message-id="2"]')!;
    expect(botIconsNear(reply, 'coder')).toBe(1);
    expect(reply.querySelector('[data-testid="bot-icon"]')?.getAttribute('aria-label')).toBe('users.bot');
    act(() => messages.root.unmount());

    // Член команды.
    const team = Object.assign(Object.create(Team.prototype) as Team, {
      id: 1,
      name: 'core',
      members: [
        { user_id: 2, name: 'bob', kind: 'human' },
        { user_id: 4, name: 'coder', kind: 'bot' },
      ],
      projects: [],
    });
    const teams = render(
      <TeamList teams={[team]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate={false} />,
    );
    expect(botIconsNear(teams.container, '@coder')).toBe(1);
    expect(botIconsNear(teams.container, '@bob')).toBe(0);
    act(() => teams.root.unmount());

    // Держатель и гость станции.
    const ws = new Workstation({
      id: 3,
      name: 'build',
      state: 'ready',
      holder_id: 4,
      holder_name: 'coder',
      holder_kind: 'bot',
      guests: [{ user_id: 5, name: 'reviewer', kind: 'bot', folder: '/work/project/docs' }],
    });
    const station = render(<WorkstationCard ws={ws} onChanged={() => {}} />);
    expect(station.container.querySelectorAll('[data-testid="bot-icon"]').length).toBe(2);
    act(() => station.root.unmount());
  });

  it('у человека, включившего своего агента, значка бота нет', () => {
    const { container, root } = render(<MessageList chat={chat()} />);
    const standIn = container.querySelector('[data-message-id="3"]')!;
    expect(standIn.getAttribute('data-origin')).toBe('agent');
    expect(standIn.querySelector('[data-testid="bot-icon"]')).toBeNull();
    act(() => root.unmount());
  });

  it('при входе под ботом человек видит предупреждение, что это пользователь бота', () => {
    meState.user = { id: 4, name: 'coder', kind: 'bot', is_super_user: false };
    const asBot = render(<BotLoginWarning />);
    const alert = asBot.container.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain('users.botLoginWarning');
    act(() => asBot.root.unmount());

    // Обычный вход — предупреждения нет.
    meState.user = { id: 1, name: 'alice', kind: 'human', is_super_user: false };
    const asPerson = render(<BotLoginWarning />);
    expect(asPerson.container.querySelector('[role="alert"]')).toBeNull();
    act(() => asPerson.root.unmount());
  });
});
