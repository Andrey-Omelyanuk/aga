import { describe, expect, it } from 'vitest';
import type { ChatMessage, ChatThread } from './Chat';
import {
  buildFeed,
  findMessagePath,
  findThreadPath,
  lastMessageId,
  plainPreview,
  threadAt,
  threadHasQuestion,
} from './feed';

const at = (time: string, day = '06') => new Date(`2026-09-${day}T${time}`).toISOString();

function msg(id: number, author: number, time: string, extra: Partial<ChatMessage> = {}): ChatMessage {
  return { id, author_id: author, body: `m${id}`, created_at: at(time), ...extra };
}
const step = (id: number, author: number, time: string) => msg(id, author, time, { kind: 'step' });

/** Лента коротко: автор и элементы (`5+6` — блок шагов). */
const shape = (messages: ChatMessage[]) =>
  buildFeed(messages).map((g) => [
    g.authorId,
    ...g.items.map((i) => (i.type === 'steps' ? i.steps.map((s) => s.id).join('+') : i.message.id)),
  ]);

describe('buildFeed', () => {
  it('группирует реплики по автору, шаги подряд — в один блок', () => {
    expect(
      shape([
        msg(1, 1, '10:00'),
        msg(2, 2, '10:01'),
        step(3, 2, '10:02'),
        step(4, 2, '10:03'),
        msg(5, 2, '10:04'),
        step(6, 2, '10:05'),
      ]),
    ).toEqual([
      [1, 1],
      [2, 2, '3+4', 5, '6'],
    ]);
  });

  it('пауза между репликами начинает новую группу, долгая команда — нет', () => {
    expect(shape([msg(1, 1, '10:00'), msg(2, 1, '10:30')])).toEqual([[1, 1], [1, 2]]);
    expect(shape([msg(1, 1, '10:00'), step(2, 1, '10:30'), msg(3, 1, '10:50')])).toEqual([[1, 1, '2', 3]]);
  });

  it('новый день отделяется и рвёт группу', () => {
    const groups = buildFeed([
      msg(1, 1, '23:58'),
      msg(2, 1, '23:59'),
      msg(3, 1, '00:01', { created_at: at('00:01', '07') }),
    ]);
    expect(groups.map((g) => g.startsDay)).toEqual([true, true]);
    expect(groups[0].items).toHaveLength(2);
  });
});

describe('нити', () => {
  const thread = (id: number, start: number, extra: Partial<ChatThread> = {}): ChatThread => ({
    id,
    title: null,
    state: 'OPEN',
    start_message_id: start,
    participants: [],
    messages: [],
    threads: [],
    ...extra,
  });
  const tree = [
    thread(10, 1, {
      messages: [msg(20, 1, '10:00')],
      threads: [thread(11, 20, { messages: [msg(30, 2, '10:01', { pending_question: true })] })],
    }),
    thread(12, 2),
  ];

  it('путь к вложенной нити и нить по пути', () => {
    expect(findThreadPath(tree, 20)).toEqual([10, 11]);
    expect(findThreadPath(tree, 99)).toBeNull();
    expect(threadAt(tree, [10, 11])?.id).toBe(11);
    expect(threadAt(tree, [12, 11])).toBeNull();
  });

  it('путь до сообщения — нить, где оно лежит, а не та, что от него начата', () => {
    const chat = { messages: [msg(1, 1, '09:00'), msg(2, 1, '09:01')], threads: tree };
    expect(findMessagePath(chat, 1)).toEqual([]);
    expect(findMessagePath(chat, 20)).toEqual([10]);
    expect(findMessagePath(chat, 30)).toEqual([10, 11]);
    expect(findMessagePath(chat, 99)).toBeNull();
  });

  it('вопрос виден у нити, внутри которой он вложен', () => {
    expect(threadHasQuestion(tree[0])).toBe(true);
    expect(threadHasQuestion(tree[1])).toBe(false);
  });

  it('граница «прочитано» учитывает нити', () => {
    expect(lastMessageId([msg(5, 1, '10:00')], tree)).toBe(30);
    expect(lastMessageId([], [])).toBe(0);
  });
});

describe('plainPreview', () => {
  it('первая содержательная строка без разметки', () => {
    expect(plainPreview('\n## **Готово**\n\nдальше')).toBe('Готово');
    expect(plainPreview('- [отчёт](http://x) и `код`')).toBe('отчёт и код');
    expect(plainPreview('---\n```rust\nlet x = 1;\n```')).toBe('let x = 1;');
    expect(plainPreview('snake_case и 2 * 2')).toBe('snake_case и 2 * 2');
  });

  it('звёздочки вместо ключа видны и в превью', () => {
    expect(plainPreview('`***`')).toBe('***');
  });
});
