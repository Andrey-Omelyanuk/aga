import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';
import { observable } from 'mobx';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import ChatPage from './chat';
import type { PubSubEvent } from '@/services/pub-sub';
import http from '@/services/http';
import { loadChatDetail } from '@/models/chat';
import { Shortcut } from '@/models/project';
import { User } from '@/models/core';
import { click, field, renderLoaded, type } from '@/test/render';

let eventHandler: ((event: PubSubEvent) => void) | null = null;

// Сокращения и пользователи системы (не только участники чата) для подсказки
// в поле ввода: тесты подставляют свои до рендера.
let shortcutItems: any[] = [];
let userItems: any[] = [];

vi.mock('@/services/pub-sub', () => ({
  default: {
    on_event: (h: (event: PubSubEvent) => void) => {
      eventHandler = h;
      return () => {
        eventHandler = null;
      };
    },
  },
}));

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), put: vi.fn() },
  API_BASE: 'http://api.test',
}));

// Текущий пользователь — alice (id 1).
vi.mock('@/services/me', () => ({
  default: { user: { id: 1, name: 'alice', kind: 'human', is_super_user: false } },
}));

vi.mock('@/models/chat', async (importOriginal) => ({
  // Настоящие messageApi/addMessage — поверх замоканного http.
  ...(await importOriginal<typeof import('@/models/chat')>()),
  loadChatDetail: vi.fn(),
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

vi.mock('@/utils/mobx', () => ({
  useQuery: (model: unknown) => [
    { items: model === Shortcut ? shortcutItems : model === User ? userItems : [] },
  ],
}));

const alice = { id: 1, name: 'alice', kind: 'human' };
const bob = { id: 2, name: 'bob', kind: 'human' };
const coder = { id: 2, name: 'coder', kind: 'bot' };

/** Сообщение alice; тестам нужны не все поля. */
const msg = (id: number, body: string, extra: object = {}) => ({
  id,
  body,
  author_id: 1,
  created_at: '2026-09-06T10:00:00Z',
  ...extra,
});

/** Чат, где от сообщения «задача» идёт нить «Обсуждение». */
const withThread = () => ({
  participants: [alice],
  messages: [msg(5, 'задача')],
  threads: [
    {
      id: 9,
      title: null,
      state: 'OPEN',
      start_message_id: 5,
      participants: [alice],
      messages: [msg(20, 'Что падает?', { title: 'Обсуждение' })],
      threads: [] as object[],
    },
  ],
});

/** Открыть чат; `fields` — его деталь поверх пустого открытого чата. */
async function open(fields: object = {}, id = 42): Promise<HTMLElement> {
  const chat: any = observable({
    id, title: 'Тест', state: 'OPEN', participants: [], messages: [], threads: [], ...fields,
  });
  vi.mocked(loadChatDetail).mockResolvedValue(chat);
  const { container } = await renderLoaded(
    <MemoryRouter initialEntries={[`/chat/${id}`]}>
      <Routes>
        <Route path="chat" element={<div data-testid="chat-list-route" />} />
        <Route path="chat/:id" element={<ChatPage />} />
      </Routes>
    </MemoryRouter>,
  );
  return container;
}

/** Событие общего канала. */
const emit = (event: PubSubEvent) => act(async () => eventHandler!(event));

/** В чате появилось сообщение; `extra` — его поля. */
const messageEvent = (chatId: number, body = 'новое', extra: object = {}) =>
  emit({ type: 'message', chat_id: chatId, message_id: 31, message: msg(31, body, extra) });

/** Отправленные сообщения (кроме них POST-ом уходит отметка «прочитано»). */
const sentMessages = () =>
  vi.mocked(http.post).mock.calls.filter(([url]) => String(url).endsWith('/messages'));

/** Кнопка, чей текст или подпись содержит ключ. */
const button = (container: Element, label: string): HTMLButtonElement =>
  [...container.querySelectorAll('button')].find(
    (b) => b.textContent?.includes(label) || b.getAttribute('aria-label') === label,
  )!;

const byTestId = (container: Element, id: string) => container.querySelector(`[data-testid="${id}"]`);
const chatInput = (container: Element) => field<HTMLTextAreaElement>(container, 'chat.messagePlaceholder');

function keyDown(el: Element, key: string) {
  act(() => {
    el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
  });
}

beforeEach(() => {
  vi.mocked(loadChatDetail).mockReset();
  vi.mocked(http.get).mockReset();
  vi.mocked(http.get).mockResolvedValue({ data: [] });
  vi.mocked(http.post).mockReset();
  vi.mocked(http.post).mockResolvedValue({});
  eventHandler = null;
  shortcutItems = [];
  userItems = [];
});

describe('ChatPage', () => {
  it('сообщение из события видно сразу: чат не перечитывается', async () => {
    const container = await open(withThread());
    vi.mocked(loadChatDetail).mockClear();
    // Автор не из участников: написав в чат, участником не становятся.
    await messageEvent(42, 'привет', { author_id: 7 });
    // Повторная доставка сообщение не удваивает.
    await messageEvent(42, 'привет', { author_id: 7 });
    const texts = [...container.querySelectorAll('.chat-md')].map((m) => m.textContent?.trim());
    expect(texts).toEqual(['задача', 'привет']);
    expect(loadChatDetail).not.toHaveBeenCalled();
  });

  it('сообщение из события ложится в свою нить, на любой глубине', async () => {
    const chat = withThread();
    chat.threads[0].threads = [
      { id: 10, title: null, state: 'OPEN', start_message_id: 20, participants: [alice], threads: [],
        messages: [msg(21, 'глубже', { title: 'Вложенная' })] },
    ];
    const container = await open(chat);
    vi.mocked(loadChatDetail).mockClear();
    await messageEvent(10, 'ещё глубже');
    expect(container.textContent).not.toContain('ещё глубже');
    await click(button(container, 'Обсуждение'));
    await click(button(byTestId(container, 'thread-panel')!, 'Вложенная'));
    expect(byTestId(container, 'thread-panel')?.textContent).toContain('ещё глубже');
    expect(loadChatDetail).not.toHaveBeenCalled();
  });

  it('сообщение другого чата открытый не трогает', async () => {
    const container = await open(withThread());
    vi.mocked(loadChatDetail).mockClear();
    await messageEvent(43, 'чужое');
    await emit({ type: 'chat', action: 'agent_started', chat_id: 43 });
    expect(container.textContent).not.toContain('чужое');
    expect(loadChatDetail).not.toHaveBeenCalled();
  });

  it.each<[string, object, () => Promise<void>]>([
    ['первое сообщение: по нему чат получает имя', { participants: [alice] }, () => messageEvent(42)],
    [
      'сообщение пришло без текста: слишком длинное',
      withThread(),
      () => emit({ type: 'message', chat_id: 42, message_id: 31, message: null }),
    ],
    [
      'в нити чата изменилось не сообщение',
      withThread(),
      () => emit({ type: 'chat', action: 'agent_started', chat_id: 9 }),
    ],
    ['связь восстановилась: события могли пропасть', withThread(), () => emit({ type: 'connected' })],
  ])('чат перечитывается: %s', async (_, chat, happen) => {
    await open(chat);
    vi.mocked(loadChatDetail).mockClear();
    await happen();
    expect(loadChatDetail).toHaveBeenCalledWith(42);
  });

  it('чат не перечитался — на экране остаётся прежний', async () => {
    const container = await open(withThread());
    vi.mocked(loadChatDetail).mockRejectedValue(new Error('502'));
    await emit({ type: 'connected' });
    expect(container.textContent).toContain('задача');
  });

  it('при ошибке отправки текст остаётся в поле ввода', async () => {
    const container = await open();
    vi.mocked(http.post).mockRejectedValue(new Error('500'));
    type(chatInput(container), 'важный текст');
    await click(button(container, 'chat.send'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/messages', { body: 'важный текст' });
    expect(chatInput(container).value).toBe('важный текст');
  });

  it('подряд идущие реплики одного автора — под одним именем', async () => {
    const container = await open({
      participants: [alice, bob],
      messages: [msg(7, 'раз'), msg(8, 'два'), msg(9, 'три', { author_id: 2 })],
    });
    const row = (id: number) => container.querySelector(`[data-message-id="${id}"]`)!;
    expect(row(7).textContent).toContain('alice');
    expect(row(8).textContent).not.toContain('alice');
    expect(row(8).getAttribute('data-author')).toBe('alice');
    expect(row(9).textContent).toContain('bob');
  });

  it('текст сообщения — markdown: разметка, код, упоминание; картинка — ссылкой', async () => {
    const container = await open({
      participants: [alice],
      messages: [
        msg(
          7,
          '## Готово\n\n**важно** `cargo test`\nвторая строка для @alice и @nobody\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![схема](http://evil.test/x.png?d=1)',
        ),
      ],
    });
    const md = container.querySelector('.chat-md')!;
    expect(md.querySelector('h2')?.textContent).toBe('Готово');
    expect(md.querySelector('strong')?.textContent).toBe('важно');
    expect(md.querySelector('code')?.textContent).toBe('cargo test');
    expect(md.querySelector('br')).not.toBeNull();
    expect(md.querySelector('table')).not.toBeNull();
    // Выделен только существующий пользователь.
    expect([...md.querySelectorAll('.mention')].map((m) => m.textContent)).toEqual(['@alice']);
    // Чужая картинка сама не загружается.
    expect(md.querySelector('img')).toBeNull();
    expect(md.querySelector('a')?.textContent).toBe('схема');
  });

  it('шаги агента свёрнуты в блок: внутри команда и её вывод, репликами они не выглядят', async () => {
    const step = { kind: 'step', author_id: 2, origin: 'agent' };
    const container = await open({
      participants: [coder],
      messages: [
        msg(1, 'cargo test', { ...step, hidden: '214 passed' }),
        msg(2, 'git push', { ...step, hidden: '' }),
      ],
    });
    const blocks = container.querySelectorAll<HTMLDetailsElement>('[data-testid="steps"]');
    expect(blocks).toHaveLength(1);
    expect(blocks[0].open).toBe(false);
    const steps = blocks[0].querySelectorAll('[data-testid="step"]');
    expect(steps).toHaveLength(2);
    expect(steps[0].textContent).toContain('cargo test');
    expect(steps[0].textContent).toContain('214 passed');
    expect(steps[1].textContent).toContain('chat.stepNoOutput');
    expect(byTestId(container, 'message')).toBeNull();
  });

  it('открытый вопрос агента выделен, ответ из него уходит с parent_id', async () => {
    const container = await open({
      participants: [coder],
      messages: [
        msg(4, 'обычное', { author_id: 2 }),
        msg(5, 'Сливать?', { author_id: 2, pending_question: true }),
      ],
    });
    const questions = container.querySelectorAll('[data-testid="question"]');
    expect(questions).toHaveLength(1);
    expect(questions[0].textContent).toContain('Сливать?');
    await click(button(questions[0], 'chat.reply'));
    expect(byTestId(container, 'reply-to')?.textContent).toContain('coder: Сливать?');
    type(chatInput(container), 'да');
    await click(button(container, 'chat.send'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/messages', { body: 'да', parent_id: 5 });
    // Ответили — следующее сообщение уже обычное.
    expect(byTestId(container, 'reply-to')).toBeNull();
  });

  it('пока агент работает, под лентой видно, чей он', async () => {
    expect(byTestId(await open({ workers: [coder] }), 'working')).not.toBeNull();
    expect(byTestId(await open(), 'working')).toBeNull();
  });

  it('в закрытом чате нет ни поля ввода, ни действий у сообщений', async () => {
    const container = await open({ state: 'CLOSED', messages: [msg(4, 'текст')] });
    expect(container.querySelector('textarea')).toBeNull();
    expect(byTestId(container, 'read-only')?.textContent).toBe('chat.closedReadOnly');
    expect(button(container, 'chat.reply')).toBeUndefined();
  });

  it('показанные сообщения отмечаются прочитанными — до последнего, включая нити', async () => {
    await open(withThread());
    expect(http.post).toHaveBeenCalledWith('/chats/42/read', { message_id: 20 });
  });

  it('закрыть чат может владелец — с подтверждением; остальным кнопки нет', async () => {
    const own = await open({ created_by_id: 1 });
    await click(button(own, 'chat.closeChat'));
    expect(http.post).not.toHaveBeenCalledWith('/chats/42/close', {});
    await click(button(document.querySelector('[role="dialog"]')!, 'chat.closeChat'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/close', {});

    expect(button(await open({ created_by_id: 2 }), 'chat.closeChat')).toBeUndefined();
  });

  it('неотправленный текст остаётся у своего чата', async () => {
    type(chatInput(await open({}, 77)), 'черновик');
    expect(chatInput(await open({}, 78)).value).toBe('');
    expect(chatInput(await open({}, 77)).value).toBe('черновик');
  });

  it('на странице сессии ссылки на Changes нет: изменения открываются со станции', async () => {
    const container = await open({ project_id: 5 });
    expect(container.querySelector('a[href*="/changes"]')).toBeNull();
  });

  it('начатая от сообщения нить видна у сообщения свёрнутой по своему заголовку', async () => {
    const container = await open(withThread());
    expect(container.textContent).toContain('Обсуждение');
    expect(container.textContent).not.toContain('Что падает?');
  });

  it('открытая справа нить показывает свои сообщения, и в неё можно писать', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    const panel = byTestId(container, 'thread-panel')!;
    expect(panel.textContent).toContain('Что падает?');
    expect(field(panel, 'chat.threadMessagePlaceholder')).not.toBeNull();
    expect(panel.textContent).toContain('chat.toParent');
  });

  it('начало нити от сообщения создаёт её через API и с заголовком', async () => {
    const container = await open({ ...withThread(), threads: [] });
    await click(button(container, 'chat.startThread'));
    type(field(container, 'chat.threadTitlePlaceholder'), 'Обсуждение');
    type(field(container, 'chat.firstMessagePlaceholder'), 'Что падает?');
    await click(container.querySelector('form button[type="submit"]')!);
    expect(http.post).toHaveBeenCalledWith('/messages/5/thread', {
      title: 'Обсуждение',
      body: 'Что падает?',
    });
  });

  it('отправленное из нити в родителя сообщение уходит через API', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    await click(button(container, 'chat.toParent'));
    expect(http.post).toHaveBeenCalledWith('/messages/20/to-parent', {});
  });

  it('ответ на сообщение уходит с parent_id (human-ответ агенту)', async () => {
    const container = await open(withThread());
    await click(button(container, 'chat.reply'));
    type(chatInput(container), 'Порт 8080');
    await click(button(container, 'chat.send'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/messages', { body: 'Порт 8080', parent_id: 5 });
  });

  it('внутри открытой нити от сообщения можно начать вложенную нить и вернуться из неё', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    // У сообщения нити — своя кнопка «начать нить» (вложенная нить).
    const start = () => click(button(byTestId(container, 'thread-panel')!, 'chat.startThread'));
    await start();
    await click(button(container, 'chat.threadUp'));
    expect(byTestId(container, 'thread-panel')?.textContent).toContain('Что падает?');
    // У нити самого чата уровня выше нет.
    expect(button(container, 'chat.threadUp')).toBeUndefined();

    await start();
    type(field(container, 'chat.threadTitlePlaceholder'), 'Вложенная');
    type(field(container, 'chat.firstMessagePlaceholder'), 'глубже');
    await click(container.querySelector('form button[type="submit"]')!);
    expect(http.post).toHaveBeenCalledWith('/messages/20/thread', { title: 'Вложенная', body: 'глубже' });
  });

  it('клик по ссылке в сообщении родителя открывает нить сообщения-источника', async () => {
    const chat = withThread();
    chat.messages.push(msg(30, 'Гоняю тесты.', { thread_of_id: 5 }));
    const container = await open(chat);
    // Нить свёрнута, пока не кликнут по ссылке.
    expect(container.textContent).not.toContain('Что падает?');
    await click(button(container, 'chat.fromThread'));
    expect(container.textContent).toContain('Что падает?');
  });

  it('скрытая часть сообщения свёрнута, по клику разворачивается; нет её — нет и ссылки', async () => {
    const container = await open({ messages: [msg(5, 'задача /review', { hidden: 'Проверять диф' })] });
    expect(container.textContent).not.toContain('Проверять диф');
    await click(button(container, 'chat.showHidden'));
    expect(container.textContent).toContain('Проверять диф');

    expect(button(await open({ messages: [msg(5, 'задача')] }), 'chat.showHidden')).toBeUndefined();
  });

  it('на телефоне открыт либо список, либо чат: «назад» из чата ведёт к списку /chat', async () => {
    const container = await open();
    await click(button(container, 'common.back'));
    expect(byTestId(container, 'chat-list-route')).toBeTruthy();
  });

  it('человек прикрепляет файл к сообщению: файл уходит к отправленному сообщению', async () => {
    const container = await open();
    vi.mocked(http.post).mockResolvedValue({ data: { message: { id: 7 } } });
    vi.mocked(http.put).mockResolvedValue({ data: {} });
    const input = container.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(['report'], 'report.txt');
    Object.defineProperty(input, 'files', { value: [file] });
    act(() => input.dispatchEvent(new Event('change', { bubbles: true })));
    expect(byTestId(container, 'pending-attachment')?.textContent).toContain('report.txt');
    type(chatInput(container), '');
    await click(button(container, 'chat.send'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/messages', { body: '📎 report.txt' });
    expect(http.put).toHaveBeenCalledWith('/messages/7/files', file, {
      params: { name: 'report.txt' },
      headers: { 'Content-Type': 'application/octet-stream' },
    });
    expect(byTestId(container, 'pending-attachment')).toBeNull();
  });

  it('прикреплённый файл виден у сообщения ссылкой на его адрес', async () => {
    const container = await open({
      messages: [
        msg(5, 'отчёт', {
          files: [{ name: 'report.txt', path: 'm5/report.txt', is_dir: false, size: 6, content_type: 'text/plain', address: '/f/c42~s/m5~s/report.txt~s' }],
        }),
      ],
    });
    const link = byTestId(container, 'message-file') as HTMLAnchorElement;
    expect(link.textContent).toContain('report.txt');
    expect(link.getAttribute('href')).toBe('http://api.test/f/c42~s/m5~s/report.txt~s');
  });
});

/** Пункты открытого списка подсказок; список закрыт — null. */
const hints = (container: Element) => {
  const list = container.querySelector('ul[role="listbox"]');
  return list && [...list.querySelectorAll('li')].map((li) => li.textContent);
};

const reviewShortcuts = () => [
  { id: 1, name: 'review', content: 'Проверять диф' },
  { id: 2, name: 'deploy-check', content: 'Проверка деплоя' },
];

// Подсказка одна и та же: по «/» — сокращения, по «@» — люди.
describe.each([
  ['/', 'deploy-check', 'review'],
  ['@', 'alice', 'bob'],
])('подсказка в поле ввода по «%s»', (trigger, first, second) => {
  // Начало первого имени: подходит только ему.
  const start = `${trigger}${first.slice(0, 2)}`;

  async function openInput() {
    shortcutItems = reviewShortcuts();
    const container = await open({ participants: [bob, alice] });
    return { container, input: chatInput(container) };
  }

  it('появляется в начале сообщения или после пробела, имена — по алфавиту', async () => {
    const { container, input } = await openInput();
    type(input, trigger);
    expect(hints(container)).toEqual([
      expect.stringContaining(`${trigger}${first}`),
      expect.stringContaining(`${trigger}${second}`),
    ]);
    type(input, 'сделай ');
    expect(hints(container)).toBeNull();
    type(input, `сделай ${trigger}`);
    expect(hints(container)).toHaveLength(2);
  });

  it('фильтруется по началу имени; ничего не подошло — списка нет', async () => {
    const { container, input } = await openInput();
    type(input, start);
    expect(hints(container)).toEqual([expect.stringContaining(first)]);
    type(input, `${trigger}zzz`);
    expect(hints(container)).toBeNull();
  });

  it('предлагать нечего — списка нет', async () => {
    const container = await open();
    type(chatInput(container), trigger);
    expect(hints(container)).toBeNull();
  });

  it('стрелки вниз и вверх перемещают выбор по списку', async () => {
    const { input } = await openInput();
    type(input, trigger);
    keyDown(input, 'ArrowDown');
    keyDown(input, 'Enter');
    expect(input.value).toBe(`${trigger}${second} `);

    type(input, trigger);
    keyDown(input, 'ArrowDown');
    keyDown(input, 'ArrowUp');
    keyDown(input, 'Enter');
    expect(input.value).toBe(`${trigger}${first} `);
  });

  it('Tab дополняет последнее слово и вставляет пробел, список закрывается', async () => {
    const { container, input } = await openInput();
    type(input, `сделай\n${start}`);
    keyDown(input, 'Tab');
    expect(input.value).toBe(`сделай\n${trigger}${first} `);
    expect(hints(container)).toBeNull();
  });

  it('Escape закрывает список, оставляя набранный текст как есть', async () => {
    const { container, input } = await openInput();
    type(input, start);
    expect(hints(container)).not.toBeNull();
    keyDown(input, 'Escape');
    expect(hints(container)).toBeNull();
    expect(input.value).toBe(start);
    expect(sentMessages()).toHaveLength(0);
  });

  it('клик по пункту дополняет, как Tab', async () => {
    const { container, input } = await openInput();
    type(input, start);
    act(() => {
      container.querySelector('li')!.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
    });
    expect(input.value).toBe(`${trigger}${first} `);
  });

  // Дополненное остаётся в видимом тексте: по нему ядро заполнит скрытую часть
  // или позовёт человека, как и для введённого вручную.
  it('Enter при открытом списке дополняет, без списка — отправляет дополненный текст', async () => {
    const { input } = await openInput();
    type(input, start);
    keyDown(input, 'Enter');
    expect(input.value).toBe(`${trigger}${first} `);
    expect(sentMessages()).toHaveLength(0);
    await act(async () => keyDown(input, 'Enter'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/messages', { body: `${trigger}${first}` });
  });
});

it('у сокращения в подсказке виден его текст', async () => {
  shortcutItems = reviewShortcuts();
  const container = await open();
  type(chatInput(container), '/rev');
  expect(hints(container)).toEqual([expect.stringContaining('Проверять диф')]);
});

it('по «@» после участников чата предлагаются остальные пользователи', async () => {
  userItems = [{ id: 900, name: 'aaron', kind: 'human' }, alice];
  const container = await open({ participants: [bob, alice] });
  type(chatInput(container), '@');
  expect(hints(container)).toEqual(['@alice', '@bob', '@aaron']);
});
