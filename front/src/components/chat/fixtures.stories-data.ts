import type { Chat, ChatMessage, ChatParticipant, ChatThread } from '@/models/chat';

/** Данные историй чата: переписка с агентом, как она приходит из ядра. */

const MINUTE = 60_000;
const ago = (minutes: number) => new Date(Date.now() - minutes * MINUTE).toISOString();

export const alice: ChatParticipant = { id: 1, name: 'alice', kind: 'human' };
export const bob: ChatParticipant = { id: 2, name: 'bob', kind: 'human' };
export const coder: ChatParticipant = { id: 3, name: 'coder', kind: 'bot' };
export const reviewer: ChatParticipant = { id: 4, name: 'reviewer', kind: 'bot' };
export const storyPeople = [alice, bob, coder];

let nextId = 1;
export function msg(author: ChatParticipant, minutes: number, body: string, extra: Partial<ChatMessage> = {}): ChatMessage {
  return {
    id: nextId++,
    author_id: author.id,
    body,
    created_at: ago(minutes),
    origin: author.kind === 'bot' ? 'agent' : 'user',
    ...extra,
  };
}

export const storySteps: ChatMessage[] = [
  msg(coder, 58, 'ws-1$ cd /work/project && cargo test', { kind: 'step', hidden: 'test result: ok. 214 passed; 0 failed' }),
  msg(coder, 55, 'ws-1$ git diff --stat', { kind: 'step', hidden: ' src/auth.rs | 14 +++++++++++---' }),
  msg(coder, 54, 'ws-1$ git push', { kind: 'step', hidden: '' }),
];

export const storyMessages: ChatMessage[] = [
  msg(bob, 60 * 26, '@coder проверь вход: после смены пароля старый токен ещё работает'),
  msg(bob, 60 * 26 - 1, 'Воспроизводится на dev-стенде.'),
  ...storySteps,
  msg(
    coder,
    53,
    'Исправил: при смене пароля старые токены отзываются.\n\n- `src/auth.rs`: версия пароля в токене\n- **214 тестов** проходят\n\n```rust\nif claims.pwd_version != user.pwd_version {\n    return Err(AuthError::Revoked);\n}\n```',
  ),
  msg(coder, 52, 'Сливать в `main`?', { pending_question: true }),
];

export const storyThread: ChatThread = {
  id: 40,
  title: null,
  state: 'OPEN',
  start_message_id: storyMessages[5].id,
  participants: storyPeople,
  messages: [
    msg(bob, 50, 'А что с сессиями SSO?', { title: 'Сессии SSO' }),
    msg(coder, 49, 'Их ведёт Keycloak: отзываются там же.'),
  ],
  threads: [],
  workers: [],
};

export function storyChat(id: number, extra: Partial<Chat> = {}): Chat {
  return {
    id,
    title: `Чат ${id}`,
    state: 'OPEN',
    project_id: 1,
    created_by_id: alice.id,
    frozen: false,
    pinned: false,
    participants: storyPeople,
    messages: storyMessages,
    threads: [storyThread],
    unread: 0,
    working: [],
    workers: [],
    pending_question: false,
    read_only: null,
    invitable: [reviewer],
    last_message: { id: 1, author: 'coder', body: 'Готово', created_at: ago(5) },
    ...extra,
  } as Chat;
}

export const storyChats: Chat[] = [
  storyChat(5, { title: 'Правила ревью', pinned: true }),
  storyChat(1, { title: 'Токен после смены пароля', pending_question: true, unread: 2 }),
  storyChat(2, { title: 'Обновить зависимости', working: ['coder'] }),
  storyChat(3, {
    title: 'Тёмная тема',
    created_by_id: bob.id,
    unread: 5,
    last_message: { id: 2, author: 'bob', body: '**Готово**, посмотри', created_at: ago(90) },
  }),
  storyChat(4, {
    title: 'Очень длинное название чата, которое не помещается в строку списка',
    last_message: { id: 3, author: 'alice', body: 'ок', created_at: ago(60 * 24 * 9) },
  }),
  storyChat(6, { title: 'Старый чат', state: 'CLOSED' }),
];
