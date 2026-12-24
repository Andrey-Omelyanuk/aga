import { expect, it, vi } from 'vitest';
import http from '@/services/http';
import { addMessage, findChat, loadChatDetail, type ChatMessage } from './Chat';

vi.mock('@/services/http', () => ({ default: { get: vi.fn() } }));

const msg = (id: number, body: string): ChatMessage => ({
  id,
  body,
  author_id: 1,
  created_at: '2026-12-24T10:00:00Z',
});

/** Деталь чата 42 с нитью 9, как её отдаёт ядро. */
const detail = (body: string) => ({
  data: {
    chat: { id: 42, title: 'Тест', state: 'OPEN' },
    messages: [msg(5, body)],
    threads: [{ chat: { id: 9, start_message_id: 5 }, messages: [msg(6, 'в нити')] }],
  },
});

const bodies = (messages: ChatMessage[]) => messages.map((m) => m.body);

it('сообщение, пришедшее событием, пока ядро отвечало, ответ не стирает', async () => {
  vi.mocked(http.get).mockResolvedValue(detail('задача'));
  const chat = await loadChatDetail(42);
  // Ответ уже собран в ядре без этих сообщений.
  vi.mocked(http.get).mockResolvedValue(detail('задача, перечитана'));
  const loading = loadChatDetail(42);
  addMessage(chat, msg(7, 'новое'));
  addMessage(findChat(chat, 9)!, msg(8, 'новое в нити'));
  await loading;
  expect(bodies(chat.messages)).toEqual(['задача, перечитана', 'новое']);
  expect(bodies(findChat(chat, 9)!.messages)).toEqual(['в нити', 'новое в нити']);
});

it('события пришли не по порядку — сообщения стоят по порядку', async () => {
  vi.mocked(http.get).mockResolvedValue(detail('задача'));
  const chat = await loadChatDetail(42);
  for (const id of [12, 11]) addMessage(chat, msg(id, `m${id}`));
  expect(bodies(chat.messages).slice(-2)).toEqual(['m11', 'm12']);
});
