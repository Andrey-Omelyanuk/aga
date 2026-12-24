import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';
import http from '@/services/http';
import type { CoreFile } from '@/models/files';

export interface ChatMessage {
  id: number;
  body: string;
  author_id: number;
  created_at: string;
  share_of_id: number | null;
  /** Заголовок нити: живёт на первом сообщении нити. */
  title?: string | null;
  /** Копия сообщения нити в родительском чате: ссылка на сообщение, от
   *  которого нить началась. */
  thread_of_id?: number | null;
  /** Скрытая часть — заметка, по умолчанию свёрнутая. Заполняется
   *  сокращениями (`/имя`), вводом не задаётся. */
  hidden?: string | null;
  /** Кто переслал сообщение (у копии-шара). */
  shared_by_id?: number | null;
  /** Сообщение, на которое отвечают. */
  parent_id?: number | null;
  /** Вид: 'text' — реплика, 'step' — шаг работы агента (команда в теле, вывод
   *  в `hidden`). */
  kind?: string;
  /** Вопрос агента, который ещё ждёт ответа (ответ — `parent_id` на него). */
  pending_question?: boolean;
  /** Источник: 'user' — набрано человеком, 'agent' — ответ агента от имени автора. */
  origin?: string;
  /** Артефакты сообщения (итог агента и т.п.) — приходят в детали чата
   *  (`GET /chats/:id`), отдельного запроса на сообщение нет. */
  artifacts?: ChatArtifact[];
  /** Файлы, прикреплённые к сообщению (из файлов корневого чата). */
  files?: CoreFile[];
}

export interface ChatParticipant {
  id: number;
  name: string;
  /** Вид участника: 'human' (человек) или 'bot' (бот — у имени значок).
   *  Устаревший вид 'agent' подсказка по «@» не предлагает. */
  kind?: string;
}

export interface ChatArtifact {
  title?: string;
  kind?: string;
  content?: string;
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

/** id всех нитей на любой глубине: событие из нити любого уровня
 *  перезагружает открытый чат (раньше смотрели только два уровня). */
export function collectThreadIds(threads: ChatThread[]): number[] {
  return threads.flatMap((t) => [t.id, ...collectThreadIds(t.threads ?? [])]);
}

function flattenThread(raw: any): ChatThread {
  return {
    ...raw.chat,
    messages: raw.messages ?? [],
    participants: raw.participants ?? [],
    threads: (raw.threads ?? []).map(flattenThread),
    workers: raw.working ?? [],
  };
}

@api('chats')
@model
export class Chat extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) title!: string;
  @field(STRING()) state!: string;
  /** Проект чата: чатов без проекта нет. Станции у сессии нет — станции под
   *  работу занимают агенты. */
  @field(NUMBER()) project_id: number = 0;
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

  get isOpen(): boolean {
    return this.state === 'OPEN';
  }

  participantName(id: number): string {
    return this.participants.find((p) => p.id === id)?.name ?? `#${id}`;
  }
}

// GET /chats/:id возвращает обёртку {chat, messages, participants, threads}, а
// список (/chats) — плоские строки. Разворачиваем деталь в плоский объект,
// чтобы модель совпадала со списком (updateFromRaw не трогает отсутствующие
// поля, поэтому сообщения/участники переживают повторные загрузки списка).
export async function loadChatDetail(id: number): Promise<Chat> {
  const data = (await http.get(`/chats/${id}`)).data as {
    chat: Record<string, any>;
    messages: ChatMessage[];
    participants: ChatParticipant[];
    threads?: Array<Record<string, any>>;
    working?: ChatParticipant[];
    can_write?: boolean;
  };
  const flat = {
    ...data.chat,
    messages: data.messages,
    participants: data.participants,
    threads: (data.threads ?? []).map(flattenThread),
    workers: data.working ?? [],
    can_write: data.can_write ?? true,
  };
  return Chat.getModelDescriptor().updateCachedObject(flat) as Chat;
}
/** Открыть сессию проекта: станцию сессия не выбирает — её займёт агент. */
export async function openSession(projectId: number, title?: string): Promise<Chat> {
  const data = (await http.post('/sessions', { project_id: projectId, title })).data;
  return Chat.getModelDescriptor().updateCachedObject(data) as Chat;
}

/** Операции с сообщениями, которых нет в CRUD модели `Chat`: компоненты ходят
 *  сюда, а не в `http` напрямую. */
export const messageApi = {
  /** Сообщение в чат (или нить); `parentId` — ответ на сообщение (так человек
   *  отвечает на вопрос агента `ask_human`). */
  send: (chatId: number, body: string, parentId?: number) =>
    http.post(`/chats/${chatId}/messages`, parentId != null ? { body, parent_id: parentId } : { body }),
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
