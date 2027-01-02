import { act } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { Chat } from '@/models/chat';
import preferences from '@/services/preferences';
import { ChatList } from './ChatList';
import { render } from '@/test/render';

vi.mock('@/services/http', () => ({ default: {}, API_BASE: 'http://api.test' }));

/** Смотрит alice. */
const ALICE = 1;
const BOB = 2;
const NOW = new Date().toISOString();
const last = (created_at: string, body = 'текст') => ({ id: 1, author: 'bob', body, created_at });

function chat(id: number, extra: Partial<Chat> = {}): Chat {
  return {
    id,
    title: `Чат ${id}`,
    state: 'OPEN',
    created_by_id: ALICE,
    pinned: false,
    project_id: 1,
    unread: 0,
    working: [],
    pending_question: false,
    last_message: last(NOW),
    ...extra,
  } as Chat;
}

function show(chats: Chat[], currentId: number | null = null) {
  const onSelect = vi.fn();
  const onPin = vi.fn();
  const { container } = render(
    <ChatList chats={chats} currentId={currentId} userId={ALICE} onSelect={onSelect} onPin={onPin} />,
  );
  const row = (id: number) =>
    [...container.querySelectorAll('[data-testid="chat-row"]')].find((r) =>
      r.textContent?.includes(`Чат ${id}`),
    ) as HTMLElement;
  /** Чаты списка: группа и названия в ней, сверху вниз. */
  const groups = [...container.querySelectorAll('section, details')].map((group) => [
    group.querySelector('h2, summary')!.textContent,
    ...[...group.querySelectorAll('[data-testid="chat-row"]')].map((r) => r.textContent!.slice(0, 5)),
  ]);
  return { container, row, onSelect, onPin, groups };
}

const pinButton = (container: Element, label: string) =>
  container.querySelector<HTMLElement>(`button[aria-label="${label}"]`)!;

describe('ChatList', () => {
  it('чат, который человек создал, лежит у него в группе «Мои»', () => {
    expect(show([chat(1)]).groups).toEqual([['chat.groupMine', 'Чат 1']]);
  });

  it('чат, куда человека позвали, лежит у него в группе «Поделились со мной»', () => {
    const { groups } = show([chat(1), chat(2, { created_by_id: BOB })]);
    expect(groups).toEqual([
      ['chat.groupMine', 'Чат 1'],
      ['chat.groupShared', 'Чат 2'],
    ]);
  });

  it('ждущий ответа чат стоит первым в своей группе', () => {
    const waiting = { pending_question: true };
    const { groups, row } = show([
      chat(1),
      chat(2, waiting),
      chat(3, { created_by_id: BOB }),
      chat(4, { created_by_id: BOB, ...waiting }),
    ]);
    expect(groups).toEqual([
      ['chat.groupMine', 'Чат 2', 'Чат 1'],
      ['chat.groupShared', 'Чат 4', 'Чат 3'],
    ]);
    expect(row(2).textContent).toContain('chat.waitsForAnswer');
  });

  it('закреплённый чат стоит над всеми группами', () => {
    const { groups } = show([
      chat(1, { pending_question: true }),
      chat(2, { created_by_id: BOB, pinned: true }),
      chat(3, { pinned: true }),
    ]);
    expect(groups).toEqual([
      ['chat.groupPinned', 'Чат 2', 'Чат 3'],
      ['chat.groupMine', 'Чат 1'],
    ]);
  });

  it('архивный чат лежит в свёрнутой группе «Архив», даже закреплённый', () => {
    const { container, groups } = show([
      chat(1),
      chat(2, { state: 'CLOSED' }),
      chat(3, { state: 'CLOSED', pinned: true }),
    ]);
    expect(groups).toEqual([
      ['chat.groupMine', 'Чат 1'],
      ['chat.groupArchive: 2', 'Чат 2', 'Чат 3'],
    ]);
    expect(container.querySelector('details')!.open).toBe(false);
    expect(container.querySelectorAll('details [aria-label="chat.unpin"]')).toHaveLength(0);
  });

  it('архив раскрыт, когда открыт чат из него, — пока человек его не свернул', () => {
    const archived = [chat(1, { state: 'CLOSED' })];
    const isOpen = () => show(archived, 1).container.querySelector('details')!.open;
    expect(isOpen()).toBe(true);
    act(() => preferences.load({ 'fold-archive': false }));
    expect(isOpen()).toBe(false);
  });

  it('у закреплённого чата кнопка открепляет, у остальных — закрепляет; чат при этом не открывается', () => {
    const chats = [chat(1), chat(2, { pinned: true })];
    const { container, onPin, onSelect } = show(chats);
    act(() => pinButton(container, 'chat.pin').click());
    expect(onPin).toHaveBeenLastCalledWith(chats[0]);
    act(() => pinButton(container, 'chat.unpin').click());
    expect(onPin).toHaveBeenLastCalledWith(chats[1]);
    expect(onSelect).not.toHaveBeenCalled();
  });

  it('у строки — последняя реплика без разметки, а пока агент работает — его работа', () => {
    const { row } = show([
      chat(1, { last_message: last(NOW, '## **Готово**') }),
      chat(2, { working: ['coder'] }),
    ]);
    expect(row(1).textContent).toContain('bob: Готово');
    expect(row(2).textContent).toContain('chat.working');
  });

  it('счётчик непрочитанного есть у остальных чатов и нет у открытого', () => {
    const { row } = show([chat(1, { unread: 3 }), chat(2, { unread: 120 }), chat(3, { unread: 2 })], 3);
    const badge = (id: number) => row(id).querySelector('[data-testid="unread"]')?.textContent;
    expect(badge(1)).toBe('3');
    expect(badge(2)).toBe('99+');
    expect(badge(3)).toBeUndefined();
  });

  it('чат без названия — «новый чат», клик открывает его', () => {
    const { container, onSelect } = show([chat(9, { title: null as never, last_message: null })]);
    const row = container.querySelector('[data-testid="chat-row"]') as HTMLElement;
    expect(row.textContent).toContain('chat.untitled');
    act(() => row.click());
    expect(onSelect).toHaveBeenCalledWith(9);
  });
});
