import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';
import http from '@/services/http';
import type { CoreFile } from '@/models/files';

export interface ChatMessage {
  id: number;
  body: string;
  author_id: number;
  created_at: string;
  /** Заголовок нити: живёт на первом сообщении нити. */
  title?: string | null;
  /** Копия сообщения нити в родительском чате: ссылка на сообщение, от
   *  которого нить началась. */
  thread_of_id?: number | null;
  /** Скрытая часть — заметка, по умолчанию свёрнутая. Заполняется
   *  сокращениями (`/имя`), вводом не задаётся. */
  hidden?: string | null;
  /** Сообщение, на которое отвечают. */
  parent_id?: number | null;
  /** Вид: 'text' — реплика, 'step' — шаг работы агента (команда в теле, вывод
   *  в `hidden`). */
  kind?: string;
  /** Вопрос агента, который ещё ждёт ответа (ответ — `parent_id` на него). */
  pending_question?: boolean;
  /** Источник: 'user' — набрано человеком, 'agent' — ответ агента от имени автора. */
  origin?: string;
  /** Файлы, прикреплённые к сообщению (из файлов корневого чата). */
  files?: CoreFile[];
}

export interface ChatParticipant {
  id: number;
  name: string;
  /** Вид участника: 'human' (человек) или 'bot' (бот — у имени значок). */
  kind?: string;
}

/** Нить — дочерний чат, привязанный к сообщению (start_message_id). Заголовок
 *  нити — title её первого сообщения. Разворачивается рекурсивно: своими
 *  сообщениями, участниками и вложенными нитями. */
export interface ChatThread {
  id: number;
  title: string | null;
  state: string;
  start_message_id: number | null;
  participants: ChatParticipant[];
  messages: ChatMessage[];
  threads: ChatThread[];
  /** Чьи агенты сейчас работают в этой нити. */
  workers?: ChatParticipant[];
}

/** Последняя реплика чата — для списка. */
export interface ChatLastMessage {
  id: number;
  author: string;
  body: string;
  created_at: string;
}

/** Сам чат или его нить на любой глубине. */
export function findChat(chat: Chat | ChatThread, id: number): Chat | ChatThread | undefined {
  if (chat.id === id) return chat;
  for (const thread of chat.threads) {
    const found = findChat(thread, id);
    if (found) return found;
  }
}

/** Показать сообщение из события, не перечитывая чат. false — перечитать всё же
 *  надо: текста в событии нет или сообщение первое (по нему чат получает имя). */
export function addMessage(chat: Chat | ChatThread, message: ChatMessage | null): boolean {
  if (!message) return false;
  const { messages } = chat;
  if (messages.some((m) => m.id === message.id)) return true;
  chat.messages = [...messages, message].sort((a, b) => a.id - b.id);
  return messages.length > 0;
}

/** Ответ ядра поверх показанного: сообщения новее ответа пришли событиями,
 *  пока он шёл, — они остаются. */
function flatten(raw: any, shown?: Chat | ChatThread) {
  const messages: ChatMessage[] = raw.messages ?? [];
  const last = messages.at(-1)?.id ?? 0;
  return {
    ...raw.chat,
    messages: [...messages, ...(shown?.messages.filter((m) => m.id > last) ?? [])],
    participants: raw.participants ?? [],
    threads: (raw.threads ?? []).map((thread: any) =>
      flatten(thread, shown?.threads.find((t) => t.id === thread.chat.id)),
    ),
    workers: raw.working ?? [],
  };
}

@api('chats')
@model
export class Chat extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) title!: string;
  @field(STRING()) state!: string;
  /** Проект чата; null — закрытый чат админа с суперадмином (`isPrivate`).
   *  Станции у сессии нет — станции под работу занимают агенты. */
  @field(NUMBER()) project_id: number | null = 0;
  @field(NUMBER()) created_by_id!: number;
  @field() participants: ChatParticipant[] = [];
  @field() messages: ChatMessage[] = [];
  @field() threads: ChatThread[] = [];
  // Из списка чатов (`GET /chats`), нити учтены в корне:
  @field() last_message: ChatLastMessage | null = null;
  @field(NUMBER()) unread: number = 0;
  /** Есть вопрос агента без ответа. */
  @field() pending_question: boolean = false;
  /** Имена тех, чьи агенты сейчас работают. */
  @field() working: string[] = [];
  // Из детали (`GET /chats/:id`):
  /** Чьи агенты работают в самом чате (без нитей). */
  @field() workers: ChatParticipant[] = [];
  /** Может ли текущий пользователь сюда писать. */
  @field() can_write: boolean = true;
  /** Имя дежурного, который ответит текущему пользователю без `@имени`. */
  @field() duty: string | null = null;
}

/** Закрытый чат — без проекта: ядро отдаёт его только админам. */
export const isPrivate = (chat: Pick<Chat, 'project_id'>): boolean => chat.project_id === null;

// GET /chats/:id возвращает обёртку {chat, messages, participants, threads}, а
// список (/chats) — плоские строки. Разворачиваем деталь в плоский объект,
// чтобы модель совпадала со списком (updateFromRaw не трогает отсутствующие
// поля, поэтому сообщения/участники переживают повторные загрузки списка).
export async function loadChatDetail(id: number): Promise<Chat> {
  const { data } = await http.get(`/chats/${id}`);
  const chats = Chat.getModelDescriptor();
  const shown = chats.cache.get(id) as Chat | undefined;
  const flat = {
    ...flatten(data, shown),
    can_write: data.can_write ?? true,
    duty: data.duty ?? null,
  };
  return chats.updateCachedObject(flat) as Chat;
}

/** Открыть сессию проекта: станцию сессия не выбирает — её займёт агент. */
export async function openSession(projectId: number, title?: string): Promise<Chat> {
  const data = (await http.post('/sessions', { project_id: projectId, title })).data;
  return Chat.getModelDescriptor().updateCachedObject(data) as Chat;
}

/** Открыть закрытый чат с суперадмином: только админ, без проекта. */
export async function openPrivateChat(): Promise<Chat> {
  const data = (await http.post('/private-chats', {})).data;
  return Chat.getModelDescriptor().updateCachedObject(data) as Chat;
}

/** Операции с сообщениями, которых нет в CRUD модели `Chat`: компоненты ходят
 *  сюда, а не в `http` напрямую. */
export const messageApi = {
  /** Сообщение в чат (или нить); `parentId` — ответ на сообщение (так человек
   *  отвечает на вопрос агента `ask_human`), `files` — id загруженных файлов,
   *  `voices` — какие из них записи голоса, чей текст уже в `body`: агент их не
   *  увидит. */
  send: (chatId: number, body: string, parentId?: number, files: number[] = [], voices: number[] = []) =>
    http.post(`/chats/${chatId}/messages`, {
      body,
      ...(parentId != null && { parent_id: parentId }),
      ...(files.length > 0 && { files }),
      ...(voices.length > 0 && { voices }),
    }),
  /** Новая нить от сообщения: заголовок и первое сообщение. */
  startThread: (messageId: number, title: string, body: string) =>
    http.post(`/messages/${messageId}/thread`, { title, body }),
  /** Копия сообщения нити в родительский чат (со ссылкой на источник). */
  toParent: (messageId: number) => http.post(`/messages/${messageId}/to-parent`, {}),
};

/** Операции с чатом целиком. */
export const chatApi = {
  /** Закрыть чат: только владелец или админ, обратно не открывается. */
  close: (chatId: number) => http.post(`/chats/${chatId}/close`, {}),
  /** Прочитано до сообщения включительно (вместе с нитями). */
  markRead: (chatId: number, messageId: number) =>
    http.post(`/chats/${chatId}/read`, { message_id: messageId }),
};
