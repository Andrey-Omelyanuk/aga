import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import type { Chat } from '@/models/chat';
import { ChatList } from './ChatList';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('@/services/http', () => ({ default: {}, API_BASE: 'http://api.test' }));

const NOW = new Date().toISOString();
const last = (created_at: string, body = 'текст') => ({ id: 1, author: 'bob', body, created_at });

function chat(id: number, extra: Partial<Chat> = {}): Chat {
  return {
    id,
    title: `Чат ${id}`,
    state: 'OPEN',
    project_id: 1,
    unread: 0,
    working: [],
    pending_question: false,
    last_message: last(NOW),
    ...extra,
  } as Chat;
}

function render(chats: Chat[], currentId: number | null = null) {
  const container = document.createElement('div');
  const root = createRoot(container);
  const onSelect = vi.fn();
  act(() => root.render(<ChatList chats={chats} currentId={currentId} onSelect={onSelect} />));
  const row = (id: number) =>
    [...container.querySelectorAll('[data-testid="chat-row"]')].find((r) =>
      r.textContent?.includes(`Чат ${id}`),
    ) as HTMLElement;
  return { container, row, onSelect, unmount: () => act(() => root.unmount()) };
}

describe('ChatList', () => {
  it('чаты разложены по группам, ждущие ответа — первыми, закрытые свёрнуты', () => {
    const { container, row, unmount } = render([
      chat(1),
      chat(2, { last_message: last('2026-01-02T10:00:00Z') }),
      chat(3, { project_id: 0 }),
      chat(4, { pending_question: true }),
      chat(5, { state: 'CLOSED', pending_question: true }),
    ]);
    const headings = [...container.querySelectorAll('h2')].map((h) => h.textContent);
    expect(headings).toEqual(['chat.groupWaiting', 'chat.today', 'chat.groupEarlier', 'chat.groupCommon']);
    expect(row(4).closest('section')?.querySelector('h2')?.textContent).toBe('chat.groupWaiting');
    expect(row(4).textContent).toContain('chat.waitsForAnswer');
    expect(row(5).closest('details')?.open).toBe(false);
    unmount();
  });

  it('у строки — последняя реплика без разметки, а пока агент работает — его работа', () => {
    const { row, unmount } = render([
      chat(1, { last_message: last(NOW, '## **Готово**') }),
      chat(2, { working: ['coder'] }),
    ]);
    expect(row(1).textContent).toContain('bob: Готово');
    expect(row(2).textContent).toContain('chat.working');
    unmount();
  });

  it('счётчик непрочитанного есть у остальных чатов и нет у открытого', () => {
    const { row, unmount } = render([chat(1, { unread: 3 }), chat(2, { unread: 120 }), chat(3, { unread: 2 })], 3);
    const badge = (id: number) => row(id).querySelector('[data-testid="unread"]')?.textContent;
    expect(badge(1)).toBe('3');
    expect(badge(2)).toBe('99+');
    expect(badge(3)).toBeUndefined();
    unmount();
  });

  it('чат без названия — «новый чат», клик открывает его', () => {
    const { container, onSelect, unmount } = render([chat(9, { title: null as never, last_message: null })]);
    const row = container.querySelector('[data-testid="chat-row"]') as HTMLElement;
    expect(row.textContent).toContain('chat.untitled');
    act(() => row.click());
    expect(onSelect).toHaveBeenCalledWith(9);
    unmount();
  });
});
