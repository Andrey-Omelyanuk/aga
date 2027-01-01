import { dayOf } from '@/utils/dates';
import type { ChatMessage, ChatThread } from './Chat';

/** Пауза, после которой реплики того же автора начинают новую группу. */
const GROUP_GAP_MS = 10 * 60 * 1000;

/** Элемент ленты: реплика или подряд идущие шаги работы агента одним блоком. */
export type FeedItem =
  | { type: 'message'; key: number; message: ChatMessage }
  | { type: 'steps'; key: number; steps: ChatMessage[] };

/** Подряд идущие элементы одного автора под одним именем. */
export interface FeedGroup {
  key: number;
  authorId: number;
  createdAt: string;
  /** Первая группа дня: перед ней — разделитель с датой. */
  startsDay: boolean;
  items: FeedItem[];
}

export const isStep = (m: ChatMessage) => m.kind === 'step';

/** Лента: группы по автору и дню, шаги агента свёрнуты в блоки. Долгая
 *  команда между шагами группу не рвёт — пауза считается только между
 *  репликами. */
export function buildFeed(messages: ChatMessage[]): FeedGroup[] {
  const groups: FeedGroup[] = [];
  let prev: ChatMessage | null = null;
  for (const message of messages) {
    let group = groups[groups.length - 1];
    const startsDay = !prev || dayOf(prev.created_at) !== dayOf(message.created_at);
    const paused =
      !!prev &&
      !isStep(prev) &&
      !isStep(message) &&
      Date.parse(message.created_at) - Date.parse(prev.created_at) > GROUP_GAP_MS;
    if (!group || startsDay || paused || group.authorId !== message.author_id) {
      group = {
        key: message.id,
        authorId: message.author_id,
        createdAt: message.created_at,
        startsDay,
        items: [],
      };
      groups.push(group);
    }
    const last = group.items[group.items.length - 1];
    if (!isStep(message)) {
      group.items.push({ type: 'message', key: message.id, message });
    } else if (last?.type === 'steps') {
      last.steps.push(message);
    } else {
      group.items.push({ type: 'steps', key: message.id, steps: [message] });
    }
    prev = message;
  }
  return groups;
}

/** Цепочка id нитей (сверху вниз) до нити, начатой от сообщения `originId`. */
export function findThreadPath(threads: ChatThread[], originId: number): number[] | null {
  for (const t of threads) {
    if (t.start_message_id === originId) return [t.id];
    const nested = findThreadPath(t.threads, originId);
    if (nested) return [t.id, ...nested];
  }
  return null;
}

/** Цепочка id нитей до нити `threadId` включительно. */
export function pathToThread(threads: ChatThread[], threadId: number): number[] | null {
  for (const t of threads) {
    if (t.id === threadId) return [t.id];
    const nested = pathToThread(t.threads, threadId);
    if (nested) return [t.id, ...nested];
  }
  return null;
}

/** Где лежит сообщение: цепочка id нитей до него, пустая — в самом чате; нет
 *  его — null. */
export function findMessagePath(
  { messages, threads }: Pick<ChatThread, 'messages' | 'threads'>,
  messageId: number,
): number[] | null {
  if (messages.some((m) => m.id === messageId)) return [];
  for (const t of threads) {
    const nested = findMessagePath(t, messageId);
    if (nested) return [t.id, ...nested];
  }
  return null;
}

/** Нить по цепочке id от корня чата; цепочка устарела — null. */
export function threadAt(threads: ChatThread[], path: number[]): ChatThread | null {
  let level = threads;
  let found: ChatThread | null = null;
  for (const id of path) {
    found = level.find((t) => t.id === id) ?? null;
    if (!found) return null;
    level = found.threads;
  }
  return found;
}

/** Есть ли в нити или вложенных в неё вопрос агента без ответа. */
export function threadHasQuestion(thread: ChatThread): boolean {
  return (
    thread.messages.some((m) => m.pending_question) || thread.threads.some(threadHasQuestion)
  );
}

/** Работает ли кто-то в нити или вложенных в неё. */
export function threadIsWorking(thread: ChatThread): boolean {
  return !!thread.workers?.length || thread.threads.some(threadIsWorking);
}

/** Наибольший id сообщения чата вместе с нитями — граница «прочитано». */
export function lastMessageId(messages: ChatMessage[], threads: ChatThread[]): number {
  return Math.max(
    0,
    ...messages.map((m) => m.id),
    ...threads.map((t) => lastMessageId(t.messages, t.threads)),
  );
}

/** Текст сообщения, к которому приложили файлы, а сами ничего не написали. */
export const filesCaption = (files: Array<{ name: string }>) =>
  `📎 ${files.map((f) => f.name).join(', ')}`;

/** Обращения ко всем людям сразу: `@team` — к командам проекта, `@here` — к тем, кто
 *  уже в чате. Пользователей с такими именами не бывает. */
export const COMMON_ADDRESSES = ['team', 'here'];

/** Набрал ли сообщение человек: не агент от его имени и не задача по расписанию. */
export const writtenByPerson = (message: ChatMessage) =>
  message.origin !== 'agent' && !message.scheduled;

/** Реплика одной строкой без разметки — для списка чатов и цитат. */
export function plainPreview(body: string): string {
  const line =
    body
      .split('\n')
      .map((l) => l.trim())
      .find((l) => l && !/^(```|[-|:\s]+$)/.test(l)) ?? '';
  return line
    .replace(/^(#{1,6}|>|[-*+]|\d+\.)\s+/, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    // Внутри кавычек кода разметки нет: `***` — это звёздочки.
    .replace(/`([^`]*)`|\*\*|__|~~|`/g, '$1')
    .trim();
}
