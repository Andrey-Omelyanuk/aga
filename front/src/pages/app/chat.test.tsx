import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { observable } from 'mobx';
import { Link, MemoryRouter, Route, Routes } from 'react-router-dom';
import ChatPage from './chat';
import type { PubSubEvent } from '@/services/pub-sub';
import http from '@/services/http';
import me from '@/services/me';
import { loadChatDetail } from '@/models/chat';
import { Shortcut } from '@/models/project';
import { User } from '@/models/core';
import { toaster } from '@/utils/toaster';
import { click, field, press, renderLoaded, type, unmountAll } from '@/test/render';
import { plan, planItem } from '@/components/plan/fixtures';
import { scheduledTask } from '@/components/schedule/fixtures';
import type { Plan } from '@/models/plan';

// Подписчиков двое: чат и его планы.
const eventHandlers = new Set<(event: PubSubEvent) => void>();

// Сокращения и пользователи системы (не только участники чата) для подсказки
// в поле ввода: тесты подставляют свои до рендера.
let shortcutItems: any[] = [];
let userItems: any[] = [];

// Кого просить о приглашении, строка узнаёт из параметра `name`: его и проверяем.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, params?: { name?: string }) => (params?.name ? `${key} ${params.name}` : key),
  }),
  initReactI18next: { type: '3rdParty', init: vi.fn() },
}));

vi.mock('@/services/pub-sub', () => ({
  default: {
    on_event: (h: (event: PubSubEvent) => void) => {
      eventHandlers.add(h);
      return () => eventHandlers.delete(h);
    },
  },
}));

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), put: vi.fn(), delete: vi.fn() },
  API_BASE: 'http://api.test',
}));

// Текущий пользователь — alice (id 1).
vi.mock('@/services/me', () => ({
  default: {
    user: { id: 1, name: 'alice', kind: 'human', is_super_user: false },
    get is_admin(): boolean {
      return this.user.is_super_user;
    },
  },
}));
const viewer = me.user as { is_super_user: boolean };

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
async function open(fields: object = {}, id = 42, hash = ''): Promise<HTMLElement> {
  const chat: any = observable({
    id, title: 'Тест', state: 'OPEN', created_by_id: 1, read_only: null, invitable: [],
    participants: [], messages: [], threads: [], ...fields,
  });
  vi.mocked(loadChatDetail).mockResolvedValue(chat);
  const { container } = await renderLoaded(
    <MemoryRouter initialEntries={[`/chat/${id}${hash}`]}>
      <Link to="/chat/43" data-testid="other-chat" />
      <Routes>
        <Route path="chat" element={<div data-testid="chat-list-route" />} />
        <Route path="chat/:id" element={<ChatPage />} />
      </Routes>
    </MemoryRouter>,
  );
  return container;
}

it('в шапке закрытого чата сказано, кто его видит', async () => {
  const container = await open({ is_private: true });
  expect(container.querySelector('header')?.textContent).toContain('chat.privateNote');
});

/** Событие общего канала. */
const emit = (event: PubSubEvent) => act(async () => eventHandlers.forEach((h) => h(event)));

/** В чате появилось сообщение; `extra` — его поля. */
const messageEvent = (chatId: number, body = 'новое', extra: object = {}) =>
  emit({ type: 'message', chat_id: chatId, message_id: 31, message: msg(31, body, extra) });

/** Отправленные сообщения (кроме них POST-ом уходит отметка «прочитано»). Часовой
 *  пояс уходит с каждым — о нём свой тест. */
const sentMessages = () =>
  vi
    .mocked(http.post)
    .mock.calls.filter(([url]) => String(url).endsWith('/messages'))
    .map(([url, body]) => {
      const { utc_offset: _, ...rest } = body as Record<string, unknown>;
      return [url, rest] as const;
    });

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
  vi.mocked(http.delete).mockReset();
  vi.mocked(http.delete).mockResolvedValue({});
  viewer.is_super_user = false;
  eventHandlers.clear();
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
    expect(sentMessages()).toContainEqual(['/chats/42/messages', { body: 'важный текст' }]);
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
    // Выделен только участник чата.
    expect([...md.querySelectorAll('.mention')].map((m) => m.textContent)).toEqual(['@alice']);
    // Чужая картинка сама не загружается.
    expect(md.querySelector('img')).toBeNull();
    expect(md.querySelector('a')?.textContent).toBe('схема');
  });

  it('@team и @here в сообщении человека выделены как упоминание', async () => {
    const body = '@team и @Here, релиз сегодня. @teams — не обращение';
    const container = await open({
      participants: [alice],
      messages: [
        msg(7, body),
        // У агента и в сообщении по расписанию это обычный текст.
        msg(8, body, { origin: 'agent' }),
        msg(9, body, { scheduled: true }),
      ],
    });
    const marked = [...container.querySelectorAll('.chat-md')].map((text) =>
      [...text.querySelectorAll('.mention')].map((m) => m.textContent),
    );
    expect(marked).toEqual([['@team', '@Here'], [], []]);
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
    expect(sentMessages()).toContainEqual(['/chats/42/messages', { body: 'да', parent_id: 5 }]);
    // Ответили — следующее сообщение уже обычное.
    expect(byTestId(container, 'reply-to')).toBeNull();
  });

  /** Бот-админ просит ключ; возвращает поле под его вопросом. */
  const openWithSecret = async () => {
    viewer.is_super_user = true;
    const question = { author_id: 2, pending_question: true, wants_secret: true };
    const container = await open({
      participants: [coder],
      messages: [msg(5, 'Нужен ключ', question), msg(6, 'Сливать?', { author_id: 2, pending_question: true })],
    });
    expect(container.querySelectorAll('[data-testid="secret-answer"]')).toHaveLength(1);
    return byTestId(container, 'secret-answer')!;
  };

  it('под вопросом о ключе — защищённое поле, и значение уходит мимо сообщений', async () => {
    const secret = await openWithSecret();
    const input = field<HTMLTextAreaElement>(secret, 'chat.secretValue');
    // Не подсказывается и не запоминается браузером.
    expect(input.autocomplete).toBe('off');
    expect(button(secret, 'common.save').disabled).toBe(true);
    type(input, 'sk-key');
    vi.mocked(loadChatDetail).mockClear();
    await click(button(secret, 'common.save'));
    expect(http.post).toHaveBeenCalledWith('/messages/5/secret', { value: 'sk-key' });
    expect(sentMessages()).toEqual([]);
    expect(loadChatDetail).toHaveBeenCalled();
  });

  it('защищённое поле можно закрыть без значения: уходит обычный ответ', async () => {
    const secret = await openWithSecret();
    await click(button(secret, 'chat.secretDecline'));
    expect(sentMessages()).toEqual([['/chats/42/messages', { body: 'chat.secretDeclined', parent_id: 5 }]]);
    expect(http.post).not.toHaveBeenCalledWith('/messages/5/secret', expect.anything());
  });

  it('защищённое поле видит только админ, участнику сказано, кто ответит', async () => {
    const question = { author_id: 2, pending_question: true, wants_secret: true };
    const container = await open({ participants: [coder], messages: [msg(5, 'Нужен ключ', question)] });
    expect(byTestId(container, 'secret-answer')).toBeNull();
    expect(byTestId(container, 'question')!.textContent).toContain('chat.secretForAdmin');
  });

  it('пока агент работает, под лентой видно, чей он', async () => {
    expect(byTestId(await open({ workers: [coder] }), 'working')).not.toBeNull();
    expect(byTestId(await open(), 'working')).toBeNull();
  });

  it('в архивном чате нет ни поля ввода, ни действий у сообщений', async () => {
    const container = await open({ state: 'CLOSED', read_only: 'archived', messages: [msg(4, 'текст')] });
    expect(container.querySelector('textarea')).toBeNull();
    expect(byTestId(container, 'read-only')?.textContent).toContain('chat.readOnlyArchived');
    expect(button(container, 'chat.reply')).toBeUndefined();
  });

  it('показанные сообщения отмечаются прочитанными — до последнего, включая нити', async () => {
    await open(withThread());
    expect(http.post).toHaveBeenCalledWith('/chats/42/read', { message_id: 20 });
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
      utc_offset: expect.any(Number),
    });
  });

  it('отправленное из нити в родителя сообщение уходит через API', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    await click(button(container, 'chat.toParent'));
    expect(http.post).toHaveBeenCalledWith('/messages/20/to-parent', {});
  });

  it('у поля ввода видно имя дежурного, который ответит', async () => {
    const container = await open({ ...withThread(), duty: 'helper' });
    const duty = () => container.querySelector('[data-testid="duty"]');
    expect(duty()?.textContent).toContain('chat.dutyAnswers helper');
    // Кто возьмёт ответ на сообщение, зависит от его автора.
    await click(button(container, 'chat.reply'));
    expect(duty()).toBeNull();
  });

  it('дежурного нет — о нём ни слова', async () => {
    const container = await open(withThread());
    expect(container.querySelector('[data-testid="duty"]')).toBeNull();
  });

  it('ответ на сообщение уходит с parent_id (human-ответ агенту)', async () => {
    const container = await open(withThread());
    await click(button(container, 'chat.reply'));
    type(chatInput(container), 'Порт 8080');
    await click(button(container, 'chat.send'));
    expect(sentMessages()).toContainEqual(['/chats/42/messages', { body: 'Порт 8080', parent_id: 5 }]);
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
    expect(http.post).toHaveBeenCalledWith(
      '/messages/20/thread',
      expect.objectContaining({ title: 'Вложенная', body: 'глубже' }),
    );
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
});

/** Файл сообщения, как его отдаёт ядро. */
const coreFile = (name: string, content_type: string) => ({
  name, path: `m5/${name}`, is_dir: false, size: 6, content_type, address: `/f/c42~s/m5~s/${name}~s`,
});
const urlOf = (name: string) => `http://api.test/f/c42~s/m5~s/${name}~s`;

const videoMessage = () =>
  msg(5, '📎 clip.mp4', { author_id: 2, origin: 'agent', files: [coreFile('clip.mp4', 'video/mp4')] });

/** Выбрать файлы кнопкой «Прикрепить». Как в браузере, очистка поля опустошает и
 *  уже полученный список. */
function choose(container: Element, ...files: File[]) {
  const input = container.querySelector('input[type="file"]') as HTMLInputElement;
  Object.defineProperty(input, 'files', { value: files, configurable: true });
  Object.defineProperty(input, 'value', { set: () => files.splice(0), configurable: true });
  act(() => {
    input.dispatchEvent(new Event('change', { bubbles: true }));
  });
}

/** Вставить или перетащить файлы. */
function give(el: Element, event: 'paste' | 'drop', files: File[]) {
  const data = { files, types: ['Files'] };
  const e = new Event(event, { bubbles: true, cancelable: true });
  Object.assign(e, { clipboardData: data, dataTransfer: data });
  act(() => {
    el.dispatchEvent(e);
  });
}

describe('файлы сообщений', () => {
  const photo = new File(['a'], 'a.jpg');
  const second = new File(['b'], 'b.jpg');
  const uploads = () => vi.mocked(http.put).mock.calls.map(([, file]) => (file as File).name);

  beforeEach(() => {
    vi.mocked(http.put).mockReset();
    let id = 70;
    vi.mocked(http.put).mockImplementation(async () => ({ data: { id: ++id } }));
  });

  it('к одному сообщению прикрепляется несколько файлов', async () => {
    const container = await open();
    choose(container, photo);
    give(chatInput(container), 'paste', [second]);
    give(byTestId(container, 'composer')!, 'drop', [new File(['c'], 'c.mp4'), new File(['d'], 'd.txt')]);
    await click(button(container, 'files.detach: d.txt'));
    type(chatInput(container), 'сделай ролик');
    await click(button(container, 'chat.send'));

    expect(vi.mocked(http.put).mock.calls[0]).toEqual([
      '/chats/42/files',
      photo,
      { params: { name: 'a.jpg' }, headers: { 'Content-Type': 'application/octet-stream' } },
    ]);
    expect(uploads()).toEqual(['a.jpg', 'b.jpg', 'c.mp4']);
    expect(sentMessages()).toEqual([
      ['/chats/42/messages', { body: 'сделай ролик', files: [71, 72, 73] }],
    ]);
    expect(byTestId(container, 'pending-attachment')).toBeNull();
    expect(chatInput(container).value).toBe('');
  });

  it('файлы можно отправить без текста: сообщение подписано их именами', async () => {
    const container = await open({
      messages: [
        msg(5, '📎 a.jpg, b.jpg', {
          files: [coreFile('a.jpg', 'image/jpeg'), coreFile('b.jpg', 'image/jpeg')],
        }),
      ],
    });
    expect(container.querySelectorAll('[data-testid="message"] img')).toHaveLength(2);
    expect(byTestId(container, 'message')!.textContent).not.toContain('📎');
    choose(container, photo, second);
    await click(button(container, 'chat.send'));
    expect(sentMessages()[0][1]).toEqual({ body: '📎 a.jpg, b.jpg', files: [71, 72] });
  });

  it('если файл не загрузился, сообщение не уходит, а текст и файлы остаются в поле ввода', async () => {
    const container = await open();
    choose(container, photo, second);
    type(chatInput(container), 'сделай ролик');
    vi.mocked(http.put)
      .mockResolvedValueOnce({ data: { id: 5 } })
      .mockRejectedValueOnce(new Error('сеть'));
    await click(button(container, 'chat.send'));
    expect(sentMessages()).toEqual([]);
    expect(toaster.show).toHaveBeenCalledWith({ message: 'files.attachError', intent: 'danger' });
    expect(chatInput(container).value).toBe('сделай ролик');
    const pending = byTestId(container, 'pending-attachment')!;
    expect(pending.textContent).toContain('a.jpg');
    expect(pending.textContent).toContain('b.jpg');

    // Повтор загружает только то, что не загрузилось.
    vi.mocked(http.put).mockClear();
    await click(button(container, 'chat.send'));
    expect(uploads()).toEqual(['b.jpg']);
    expect(sentMessages()).toHaveLength(1);
    expect((sentMessages()[0][1] as { files: number[] }).files[0]).toBe(5);
  });

  it('прикреплённая фотография видна прямо в чате', async () => {
    const container = await open({
      messages: [msg(5, 'фото', { files: [coreFile('a.jpg', 'image/jpeg')] })],
    });
    const image = container.querySelector('[data-testid="message"] img')!;
    expect(image.getAttribute('src')).toBe(urlOf('a.jpg'));
    expect(image.getAttribute('alt')).toBe('a.jpg');
    expect(byTestId(container, 'message')!.textContent).toContain('фото');
  });

  it('фотография по клику открывается в полный размер', async () => {
    const container = await open({
      messages: [msg(5, 'фото', { files: [coreFile('a.jpg', 'image/jpeg')] })],
    });
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    await click(container.querySelector('[data-testid="message"] img')!);
    const dialog = document.querySelector('[role="dialog"]')!;
    expect(dialog.querySelector('img')!.getAttribute('src')).toBe(urlOf('a.jpg'));
    expect(dialog.querySelector('a')!.getAttribute('href')).toBe(urlOf('a.jpg'));
  });

  it.each([
    ['видео', 'video', 'clip.mp4', 'video/mp4'],
    ['звук', 'audio', 'voice.mp3', 'audio/mpeg'],
  ])('прикреплённое %s проигрывается прямо в чате', async (_, tag, name, type) => {
    const container = await open({ messages: [msg(5, 'вот', { files: [coreFile(name, type)] })] });
    const player = container.querySelector(`[data-testid="message"] ${tag}`)!;
    expect(player.getAttribute('src')).toBe(urlOf(name));
    expect(player.hasAttribute('controls')).toBe(true);
    // Ролик не качается, пока его не включили.
    expect(player.getAttribute('preload')).toBe('metadata');
  });

  it('файл, который браузер показать не может, остаётся ссылкой', async () => {
    const container = await open({
      messages: [
        msg(5, 'отчёт', { files: [coreFile('report.txt', 'text/plain'), coreFile('old.mkv', 'video/x-matroska')] }),
      ],
    });
    const links = () => [...container.querySelectorAll('[data-testid="message-file"]')];
    expect(links().map((a) => a.textContent)).toEqual(['report.txt']);
    // Видео в формате, которого браузер не знает.
    act(() => {
      container.querySelector('video')!.dispatchEvent(new Event('error'));
    });
    expect(links().map((a) => a.getAttribute('href'))).toEqual([urlOf('report.txt'), urlOf('old.mkv')]);
  });

  it('кнопка у видео ставит в ответ текущее время ролика', async () => {
    const pause = vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {});
    const container = await open({ messages: [videoMessage(), msg(6, 'смотрю')] });
    const video = container.querySelector('video')!;
    Object.defineProperty(video, 'currentTime', { value: 7.8, configurable: true });
    await click(button(container, 'files.remark'));
    expect(pause).toHaveBeenCalled();
    expect(chatInput(container).value).toBe('0:07 — ');
    expect(byTestId(container, 'reply-to')!.textContent).toContain('clip.mp4');

    // Следующее замечание — с новой строки, написанное остаётся.
    type(chatInput(container), '0:07 — темно');
    Object.defineProperty(video, 'currentTime', { value: 65, configurable: true });
    await click(button(container, 'files.remark'));
    expect(chatInput(container).value).toBe('0:07 — темно\n1:05 — ');
    type(chatInput(container), '0:07 — темно\n1:05 — резко');
    await click(button(container, 'chat.send'));
    expect(sentMessages()[0][1]).toEqual({ body: '0:07 — темно\n1:05 — резко', parent_id: 5 });
    pause.mockRestore();
  });

  it('в чате только для чтения видео смотрят, но замечаний не пишут', async () => {
    const container = await open({ read_only: 'not_in_team', messages: [videoMessage()] });
    expect(container.querySelector('video')).toBeTruthy();
    expect(button(container, 'files.remark')).toBeUndefined();
  });

  it('новая версия видео приходит новым сообщением, прежняя остаётся в чате', async () => {
    const container = await open({ messages: [videoMessage()] });
    const files = [{ ...coreFile('clip.mp4', 'video/mp4'), address: '/f/c42~s/m31~s/clip.mp4~v2' }];
    await messageEvent(42, '📎 clip.mp4', { author_id: 2, origin: 'agent', files });
    const players = [...container.querySelectorAll('video')];
    expect(players.map((v) => v.getAttribute('src'))).toEqual([
      urlOf('clip.mp4'),
      'http://api.test/f/c42~s/m31~s/clip.mp4~v2',
    ]);
  });
});

describe('голос', () => {
  const track = { stop: vi.fn() };
  const getUserMedia = vi.fn();
  const transcripts = () =>
    vi.mocked(http.post).mock.calls.map(([url]) => String(url)).filter((url) => url.endsWith('/transcript'));

  /** Браузер, который пишет `formats`: по `stop` отдаёт записанное. */
  let formats: string[];
  class FakeRecorder {
    static isTypeSupported = (type: string) => formats.includes(type.split(';')[0]);
    state = 'inactive';
    ondataavailable = (_: { data: Blob }) => {};
    onstop = () => {};
    start() {
      this.state = 'recording';
    }
    stop() {
      this.state = 'inactive';
      this.ondataavailable({ data: new Blob(['голос']) });
      this.onstop();
    }
  }

  /** Расшифровка каждой следующей записи; ошибка — отказ с этой причиной. */
  function hear(...answers: Array<string | Error>) {
    vi.mocked(http.post).mockImplementation(async (url) => {
      if (!String(url).endsWith('/transcript')) return {};
      const answer = answers.shift();
      if (answer instanceof Error) throw { response: { data: answer.message } };
      return { data: { text: answer } };
    });
  }

  const fire = (target: EventTarget, event: Event) =>
    act(async () => {
      target.dispatchEvent(event);
    });
  const mic = (container: Element) => button(container, 'chat.recordVoice');
  const recording = (container: Element) => !!button(container, 'chat.recordingVoice');
  const press = (container: Element) =>
    fire(mic(container), new MouseEvent('pointerdown', { bubbles: true, button: 0 }));
  /** Отпустить через `ms` — где угодно на странице, не обязательно на кнопке. */
  const release = (ms = 2000) => {
    vi.setSystemTime(Date.now() + ms);
    return fire(document.body, new MouseEvent('pointerup', { bubbles: true }));
  };
  const space = (type: 'keydown' | 'keyup', init: KeyboardEventInit = {}) =>
    new KeyboardEvent(type, { code: 'Space', key: ' ', bubbles: true, cancelable: true, ...init });

  async function record(container: Element) {
    await press(container);
    await release();
  }

  beforeEach(() => {
    formats = ['audio/webm', 'audio/mp4'];
    vi.useFakeTimers({ toFake: ['Date'] });
    track.stop.mockReset();
    getUserMedia.mockReset().mockResolvedValue({ getTracks: () => [track] });
    vi.stubGlobal('MediaRecorder', FakeRecorder);
    Object.defineProperty(navigator, 'mediaDevices', { value: { getUserMedia }, configurable: true });
    vi.mocked(toaster.show).mockReset();
    vi.mocked(http.put).mockReset();
    let id = 70;
    vi.mocked(http.put).mockImplementation(async () => ({ data: { id: ++id } }));
    return () => {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    };
  });

  it('запись идёт, пока держат кнопку микрофона, и заканчивается, когда её отпустили', async () => {
    hear('Почини вход');
    const container = await open();
    type(chatInput(container), '');
    await press(container);
    expect(recording(container)).toBe(true);
    expect(http.put).not.toHaveBeenCalled();
    await release();
    expect(recording(container)).toBe(false);
    expect(sentMessages()[0][1]).toMatchObject({ body: 'Почини вход' });
  });

  it('Ctrl+Пробел записывает голос так же, как кнопка', async () => {
    hear('Почини вход');
    const container = await open();
    const input = chatInput(container);
    type(input, '');
    await fire(input, space('keydown'));
    expect(recording(container)).toBe(false);

    await fire(input, space('keydown', { ctrlKey: true }));
    expect(recording(container)).toBe(true);
    // Ctrl отпустили первым: запись идёт, автоповтор пробела в текст не попадает.
    const repeat = space('keydown', { repeat: true });
    await fire(input, repeat);
    expect(repeat.defaultPrevented).toBe(true);
    // Клик мышью запись с клавиши не заканчивает.
    await release();
    expect(recording(container)).toBe(true);
    await fire(input, space('keyup'));
    expect(recording(container)).toBe(false);
    expect(sentMessages()[0][1]).toMatchObject({ body: 'Почини вход' });
    expect(http.put).toHaveBeenCalledTimes(1);
  });

  it('клавиша записывает в то поле, с которым работали последним', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    const [main, thread] = [...container.querySelectorAll('[data-testid="composer"]')];
    const hold = async () => {
      // Фокус ни в одном из полей: человек щёлкнул по ленте.
      act(() => (document.activeElement as HTMLElement).blur());
      await fire(document.body, space('keydown', { ctrlKey: true }));
      const where = [recording(main), recording(thread)];
      vi.setSystemTime(Date.now() + 2000);
      await fire(document.body, space('keyup'));
      return where;
    };
    expect(await hold()).toEqual([false, true]);
    act(() => main.querySelector('textarea')!.focus());
    expect(await hold()).toEqual([true, false]);
  });

  it('короткое нажатие записи не оставляет, а подсказывает, что кнопку держат', async () => {
    const container = await open();
    await press(container);
    await release(100);
    expect(toaster.show).toHaveBeenCalledWith({ message: 'chat.holdToRecord' });
    expect(track.stop).toHaveBeenCalledTimes(1);

    // Отпустили, пока браузер спрашивал разрешение: микрофон сам не включается.
    let allow = (_: object) => {};
    getUserMedia.mockReturnValue(new Promise((resolve) => (allow = resolve)));
    await press(container);
    await release();
    await act(async () => allow({ getTracks: () => [track] }));
    expect(recording(container)).toBe(false);
    expect(track.stop).toHaveBeenCalledTimes(2);
    expect(toaster.show).toHaveBeenCalledTimes(2);
    expect(http.put).not.toHaveBeenCalled();
  });

  it('уход из окна заканчивает запись, записанное остаётся', async () => {
    const container = await open();
    await fire(chatInput(container), space('keydown', { ctrlKey: true }));
    vi.setSystemTime(Date.now() + 2000);
    await fire(window, new Event('blur'));
    expect(recording(container)).toBe(false);
    expect(http.put).toHaveBeenCalledTimes(1);
  });

  it('записанный голос прикрепляется к будущему сообщению файлом звука', async () => {
    hear(new Error('распознавание речи не настроено'));
    const container = await open();
    await record(container);
    const [url, file] = vi.mocked(http.put).mock.calls[0] as [string, File];
    expect(url).toBe('/chats/42/files');
    expect(file.name).toMatch(/^voice-\d{4}(-\d\d){5}\.weba$/);
    expect(await file.text()).toBe('голос');
    expect(byTestId(container, 'pending-attachment')!.textContent).toContain(file.name);
    expect(track.stop).toHaveBeenCalled();
  });

  it.each([
    ['Firefox', ['audio/webm', 'audio/ogg'], 'ogg'],
    ['Safari', ['audio/mp4'], 'm4a'],
  ])('%s записывает голос в формате, где у звука есть длительность', async (_, supported, ext) => {
    formats = supported;
    const container = await open();
    await record(container);
    expect((vi.mocked(http.put).mock.calls[0][1] as File).name).toMatch(new RegExp(`\\.${ext}$`));
  });

  it('расшифрованный голос сразу уходит сообщением, вместе с записью', async () => {
    hear('Почини вход', 'И выход');
    const container = await open();
    type(chatInput(container), '');
    await record(container);
    expect(transcripts()).toEqual(['/chats/42/files/71/transcript']);
    // `voices` — запись, чей текст уже в сообщении: агент её не увидит.
    expect(sentMessages()).toEqual([['/chats/42/messages', { body: 'Почини вход', files: [71], voices: [71] }]]);
    expect(http.put).toHaveBeenCalledTimes(1);
    expect(chatInput(container).value).toBe('');
    expect(byTestId(container, 'pending-attachment')).toBeNull();
    // Следующая запись — следующее сообщение.
    await record(container);
    expect(sentMessages()[1][1]).toEqual({ body: 'И выход', files: [72], voices: [72] });
  });

  it('написанное в поле и приложенные файлы уходят вместе с голосом', async () => {
    hear('почини вход');
    const container = await open();
    type(chatInput(container), '@coder ');
    choose(container, new File(['x'], 'song.mp3'));
    await record(container);
    // Приложенный файлом звук голосом не считается: агент его видит.
    expect(sentMessages()).toEqual([
      ['/chats/42/messages', { body: '@coder почини вход', files: [72, 71], voices: [71] }],
    ]);
  });

  it('голос уходит ответом на выбранное сообщение', async () => {
    hear('Да');
    const container = await open({ messages: [msg(5, 'Удалить станцию?')] });
    type(chatInput(container), '');
    await click(button(container, 'chat.reply'));
    await record(container);
    expect(sentMessages()[0][1]).toEqual({ body: 'Да', parent_id: 5, files: [71], voices: [71] });
    expect(byTestId(container, 'reply-to')).toBeNull();
  });

  it('если рядом осталась нерасшифрованная запись, текст ложится в поле и ждёт отправки', async () => {
    hear(new Error('сервис не ответил'), 'И выход', 'почини вход');
    const container = await open();
    type(chatInput(container), '');
    await record(container);
    await record(container);
    expect(sentMessages()).toEqual([]);
    expect(chatInput(container).value).toBe('И выход');
    // Расшифровали и её — сообщение полное.
    await click(button(byTestId(container, 'pending-attachment')!, 'chat.transcribe'));
    expect(sentMessages()[0][1]).toEqual({ body: 'И выход почини вход', files: [71, 72], voices: [71, 72] });
  });

  it('если сообщение не ушло, текст и запись остаются в поле', async () => {
    vi.mocked(http.post).mockImplementation(async (url) => {
      if (String(url).endsWith('/transcript')) return { data: { text: 'Почини вход' } };
      throw new Error('сеть');
    });
    const container = await open();
    type(chatInput(container), '');
    await record(container);
    expect(toaster.show).toHaveBeenCalledWith({ message: 'chat.sendFailed', intent: 'danger' });
    expect(chatInput(container).value).toBe('Почини вход');
    expect(byTestId(container, 'pending-attachment')!.textContent).toContain('voice-');
    // Повтор загружает запись заново — и пометка при ней.
    vi.mocked(http.post).mockReset().mockResolvedValue({});
    await click(button(container, 'chat.send'));
    expect(sentMessages()[0][1]).toEqual({ body: 'Почини вход', files: [72], voices: [72] });
  });

  it('если человек перешёл в другой чат, голос уходит в тот, где его записали', async () => {
    let heard = (_: object) => {};
    vi.mocked(http.post).mockImplementation((url) =>
      String(url).endsWith('/transcript') ? new Promise((resolve) => (heard = resolve)) : Promise.resolve({}),
    );
    const container = await open();
    type(chatInput(container), '');
    await record(container);
    const other = { id: 43, title: 'Другой', state: 'OPEN', read_only: null, invitable: [], participants: [], threads: [] };
    vi.mocked(loadChatDetail).mockImplementation(async (id) =>
      observable({ ...other, id, messages: [msg(id, `чат ${id}`)] }) as never,
    );
    await click(byTestId(container, 'other-chat')!);
    await click(button(container, 'chat.reply'));
    await act(async () => heard({ data: { text: 'Почини вход' } }));
    expect(sentMessages()).toEqual([['/chats/42/messages', { body: 'Почини вход', files: [71], voices: [71] }]]);
    // Открытый чат это не трогает: ни ленту, ни выбранный в нём ответ.
    expect(container.textContent).toContain('чат 43');
    expect(container.textContent).not.toContain('чат 42');
    expect(byTestId(container, 'reply-to')).toBeTruthy();
  });

  it('ядро узнаёт, пустое ли поле ввода: команда чата работает только в начале сообщения', async () => {
    hear('#конец', 'Выполни команду конец');
    const container = await open();
    // Черновик чата переживает прошлый тест.
    type(chatInput(container), '');
    await record(container);
    expect(sentMessages()[0][1]).toMatchObject({ body: '#конец' });
    type(chatInput(container), 'Скажи:');
    await record(container);
    const asked = vi.mocked(http.post).mock.calls.filter(([url]) => String(url).endsWith('/transcript'));
    expect(asked.map(([, , config]) => config?.params)).toEqual([{ into_empty: true }, { into_empty: false }]);
  });

  it('если, пока голос расшифровывался, человек печатал, текст ложится в поле и ждёт отправки', async () => {
    let heard = (_: object) => {};
    vi.mocked(http.post).mockImplementation((url) =>
      String(url).endsWith('/transcript') ? new Promise((resolve) => (heard = resolve)) : Promise.resolve({}),
    );
    const container = await open();
    type(chatInput(container), '@coder');
    await press(container);
    expect(button(container, 'chat.send').disabled).toBe(true);
    keyDown(chatInput(container), 'Enter');
    await release();
    expect(byTestId(container, 'pending-attachment')!.textContent).toContain('chat.transcribing');
    keyDown(chatInput(container), 'Enter');
    // Дописанное за время расшифровки не пропадает.
    type(chatInput(container), '@coder срочно:');
    await act(async () => heard({ data: { text: 'почини вход' } }));
    expect(sentMessages()).toEqual([]);
    expect(chatInput(container).value).toBe('@coder срочно: почини вход');
    await click(button(container, 'chat.send'));
    expect(sentMessages()[0][1]).toEqual({ body: '@coder срочно: почини вход', files: [71], voices: [71] });
  });

  it('если голос не расшифрован, ничего не отправляется: запись остаётся у сообщения, а причина видна', async () => {
    hear(new Error('распознавание речи не настроено'));
    const container = await open();
    await record(container);
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'chat.transcribeFailed: распознавание речи не настроено',
      intent: 'danger',
    });
    expect(sentMessages()).toEqual([]);
    // Текста записи в сообщении нет — агент видит её файлом: `voices` пуст.
    type(chatInput(container), 'послушай');
    await click(button(container, 'chat.send'));
    expect(sentMessages()[0][1]).toEqual({ body: 'послушай', files: [71] });
  });

  it('повторно расшифрованная запись тоже уходит сразу, не загружаясь заново', async () => {
    hear(new Error('сервис не ответил'), 'Почини вход');
    const container = await open();
    type(chatInput(container), '');
    await record(container);
    const again = () => button(byTestId(container, 'pending-attachment')!, 'chat.transcribe');
    await click(again());
    expect(sentMessages()[0][1]).toEqual({ body: 'Почини вход', files: [71], voices: [71] });
    expect(http.put).toHaveBeenCalledTimes(1);
  });

  it('если микрофон недоступен, чат говорит об этом', async () => {
    getUserMedia.mockRejectedValue(new DOMException('', 'NotAllowedError'));
    const container = await open();
    await record(container);
    expect(toaster.show).toHaveBeenCalledWith({ message: 'chat.micUnavailable', intent: 'danger' });
    expect(recording(container)).toBe(false);

    // Адрес без HTTPS: браузер микрофон не даёт вовсе.
    Object.defineProperty(navigator, 'mediaDevices', { value: undefined, configurable: true });
    await record(container);
    expect(toaster.show).toHaveBeenCalledTimes(2);
  });

  it('при уходе из чата микрофон выключается', async () => {
    const container = await open();
    await press(container);
    expect(track.stop).not.toHaveBeenCalled();
    act(unmountAll);
    expect(track.stop).toHaveBeenCalled();
    expect(http.put).not.toHaveBeenCalled();
  });

  describe('общение', () => {
    // Проигрыватель один на страницу и свой `Audio` держит между тестами.
    let blocked = false;
    const speaker = {
      src: '',
      silent: true,
      onended: () => {},
      onerror: () => {},
      async play() {
        if (blocked) throw new DOMException('play() failed', 'NotAllowedError');
        speaker.silent = false;
      },
      pause: () => (speaker.silent = true),
    };
    /** Какой ответ сейчас звучит. */
    const sounding = () => (speaker.silent ? null : Number(/\d+/.exec(speaker.src)?.[0]));
    /** Запись доиграла до конца. */
    const finish = () =>
      act(async () => {
        speaker.silent = true;
        speaker.onended();
      });

    /** Чат alice с дежурным. */
    const talking = (fields: object = {}, id = 42) => open({ ...withThread(), duty: 'duty', ...fields }, id);
    const toggle = (container: Element) => button(container, 'chat.talk');
    const isOn = (container: Element) => toggle(container)?.getAttribute('aria-pressed') === 'true';
    /** Дежурный ответил; слышит его alice, если не сказано иначе. */
    const answer = (id: number, body = 'Вход починен', heard_by: number[] = [1]) =>
      emit({
        type: 'message',
        chat_id: 42,
        message_id: id,
        message: msg(id, body, { author_id: 7, origin: 'agent', heard_by }),
      });
    const say = async (container: Element, text: string) => {
      type(chatInput(container), text);
      await click(button(container, 'chat.send'));
    };

    beforeEach(() => {
      localStorage.clear();
      blocked = false;
      speaker.silent = true;
      // `new` отдаёт объект, который вернула функция.
      vi.stubGlobal('Audio', function () {
        return speaker;
      });
      URL.createObjectURL = (voice) => `blob:${(voice as Blob & { of: string }).of}`;
      URL.revokeObjectURL = () => {};
      vi.mocked(http.get).mockImplementation(async (url) => ({
        data: String(url).endsWith('/voice') ? Object.assign(new Blob(['mp3']), { of: url }) : [],
      }));
      return () => {
        me.user!.id = 1;
        localStorage.clear();
      };
    });

    it('человек включает и выключает режим «Общение» у поля ввода', async () => {
      const container = await talking();
      expect(isOn(container)).toBe(false);
      await click(toggle(container));
      expect(isOn(container)).toBe(true);
      await click(toggle(container));
      expect(isOn(container)).toBe(false);
    });

    it('там, где дежурный человеку не ответит, режима нет', async () => {
      const container = await talking();
      await click(toggle(container));
      unmountAll();
      // Дежурного сняли, а режим был включён: сообщения снова обычные.
      const alone = await talking({ duty: null });
      expect(toggle(alone)).toBeUndefined();
      await say(alone, 'Привет');
      expect(sentMessages()).toEqual([['/chats/42/messages', { body: 'Привет' }]]);
    });

    it('в нитях режима нет', async () => {
      const container = await talking();
      await click(toggle(container));
      await click(button(container, 'Обсуждение'));
      const thread = byTestId(container, 'thread-panel')!;
      expect(toggle(thread)).toBeUndefined();
      type(field(thread, 'chat.threadMessagePlaceholder'), 'в нити');
      await click(button(thread, 'chat.send'));
      expect(sentMessages()).toEqual([['/chats/9/messages', { body: 'в нити' }]]);
    });

    it('режим, включённый одним участником, у других не включается', async () => {
      const container = await talking();
      await click(toggle(container));
      unmountAll();
      // Тот же браузер, но вошёл bob.
      me.user!.id = 2;
      expect(isOn(await talking())).toBe(false);
    });

    it('включённый режим остаётся, когда человек возвращается в чат', async () => {
      const container = await talking();
      await click(toggle(container));
      unmountAll();
      expect(isOn(await talking({}, 43))).toBe(false);
      unmountAll();
      expect(isOn(await talking())).toBe(true);
    });

    it('сообщение из режима, надиктованное или набранное, просит ответить голосом, вне режима — нет', async () => {
      hear('Почини вход');
      const container = await talking();
      await say(container, 'вне режима');
      await click(toggle(container));
      await say(container, 'руками');
      await record(container);
      await click(toggle(container));
      await say(container, 'снова вне');
      expect(sentMessages().map(([, body]) => body)).toEqual([
        { body: 'вне режима' },
        { body: 'руками', talk: true },
        { body: 'Почини вход', files: [71], voices: [71], talk: true },
        { body: 'снова вне' },
      ]);
    });

    it('запись ответа видит только тот, кто спросил из режима, остальные видят текст', async () => {
      const container = await talking();
      await answer(31, 'для alice', [1]);
      await answer(32, 'для bob', [2]);
      expect(container.textContent).toContain('для bob');
      const voices = [...container.querySelectorAll('[data-testid="message-voice"]')];
      expect(voices.map((v) => v.closest('[data-message-id]')?.getAttribute('data-message-id'))).toEqual(['31']);
    });

    it('запись остаётся рядом с текстом и после выключения режима', async () => {
      const container = await talking();
      await click(toggle(container));
      await answer(31);
      await click(toggle(container));
      await click(button(container, 'chat.playVoice'));
      expect(sounding()).toBe(31);
      await click(button(container, 'chat.stopVoice'));
      expect(sounding()).toBeNull();
    });

    it('текст ответа виден сразу, не дожидаясь озвучки', async () => {
      const container = await talking();
      await click(toggle(container));
      vi.mocked(http.get).mockImplementation(() => new Promise(() => {}));
      await answer(31);
      expect(container.textContent).toContain('Вход починен');
      expect(byTestId(container, 'message-voice')?.textContent).toContain('chat.voicing');
    });

    it('ответ сам звучит у того, кто спросил, пока чат открыт', async () => {
      const container = await talking();
      await click(toggle(container));
      await answer(32, 'для bob', [2]);
      expect(sounding()).toBeNull();
      await answer(33);
      expect(sounding()).toBe(33);
      expect(http.get).toHaveBeenCalledWith('/messages/33/voice', { responseType: 'blob' });
      await act(async () => unmountAll());
      expect(sounding(), 'чат закрыли').toBeNull();
    });

    it('прежние ответы, когда чат открывают или режим включают, сами не звучат', async () => {
      const old = { messages: [msg(5, 'прежний', { heard_by: [1] })], threads: [] };
      const container = await talking(old);
      await answer(31);
      expect(sounding(), 'режим выключен').toBeNull();
      await click(toggle(container));
      expect(sounding(), 'режим включили').toBeNull();
      unmountAll();
      expect(isOn(await talking(old))).toBe(true);
      expect(sounding(), 'чат открыли с включённым режимом').toBeNull();
    });

    it('несколько ответов подряд звучат по очереди', async () => {
      await click(toggle(await talking()));
      await answer(31);
      await answer(32);
      expect(sounding()).toBe(31);
      await finish();
      expect(sounding()).toBe(32);
      await finish();
      expect(sounding()).toBeNull();
    });

    it('когда человек начинает запись, бот замолкает', async () => {
      hear('Почини вход');
      const container = await talking();
      await click(toggle(container));
      await answer(31);
      await answer(32);
      await press(container);
      expect(sounding()).toBeNull();
      await release();
      expect(sounding(), 'прерванное не возвращается').toBeNull();
    });

    it('ответ, пришедший во время записи, звучит после неё', async () => {
      hear('Почини вход');
      const container = await talking();
      await click(toggle(container));
      await press(container);
      await answer(31);
      expect(sounding()).toBeNull();
      await release();
      expect(sounding()).toBe(31);
    });

    it('когда человек выключает режим, бот замолкает', async () => {
      const container = await talking();
      await click(toggle(container));
      await answer(31);
      await answer(32);
      await click(toggle(container));
      expect(sounding()).toBeNull();
      expect(button(container, 'chat.stopVoice')).toBeUndefined();
    });

    it('если браузер не дал включить звук, чат говорит об этом', async () => {
      blocked = true;
      const container = await talking();
      await click(toggle(container));
      await answer(31);
      expect(byTestId(container, 'message-voice')?.textContent).toContain('chat.soundBlocked');
      // Нажатие браузеру подходит.
      blocked = false;
      await click(button(container, 'chat.playVoice'));
      expect(sounding()).toBe(31);
      expect(container.textContent).not.toContain('chat.soundBlocked');
    });

    it('если озвучить не удалось, текст остаётся, а причина видна', async () => {
      const container = await talking();
      await click(toggle(container));
      // Запись просили байтами — и причина приходит ими же.
      const refusal = { text: async () => 'локальный голос не запущен' };
      const data = Object.assign(new Blob([]), refusal);
      vi.mocked(http.get).mockRejectedValue({ response: { data } });
      await answer(31);
      expect(byTestId(container, 'message-voice')?.textContent).toContain(
        'chat.voiceFailed: локальный голос не запущен',
      );
      expect(container.textContent).toContain('Вход починен');
    });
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
    const named = [
      expect.stringContaining(`${trigger}${first}`),
      expect.stringContaining(`${trigger}${second}`),
    ];
    type(input, trigger);
    expect(hints(container)?.slice(0, 2)).toEqual(named);
    type(input, 'сделай ');
    expect(hints(container)).toBeNull();
    type(input, `сделай ${trigger}`);
    expect(hints(container)?.slice(0, 2)).toEqual(named);
  });

  it('фильтруется по началу имени; ничего не подошло — списка нет', async () => {
    const { container, input } = await openInput();
    type(input, start);
    expect(hints(container)).toEqual([expect.stringContaining(first)]);
    type(input, `${trigger}zzz`);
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
    expect(sentMessages()).toContainEqual(['/chats/42/messages', { body: `${trigger}${first}` }]);
  });
});

it('сокращений нет — нет и списка', async () => {
  const container = await open();
  type(chatInput(container), '/');
  expect(hints(container)).toBeNull();
});

it('у сокращения в подсказке виден его текст', async () => {
  shortcutItems = reviewShortcuts();
  const container = await open();
  type(chatInput(container), '/rev');
  expect(hints(container)).toEqual([expect.stringContaining('Проверять диф')]);
});

it('подсказка по «@» предлагает только тех людей, кого можно позвать: участников чата, за ними остальных', async () => {
  // aaron — не из команд проекта: звать его некуда.
  userItems = [{ id: 900, name: 'aaron', kind: 'human' }, alice];
  const carol = { id: 3, name: 'carol', kind: 'human' };
  const container = await open({ participants: [bob, alice], invitable: [carol] });
  type(chatInput(container), '@');
  expect(hints(container)?.slice(0, 3)).toEqual(['@alice', '@bob', '@carol']);
  type(chatInput(container), '@aa');
  expect(hints(container)).toBeNull();
});

it('подсказка по «@» в нити предлагает тех же, что и в чате', async () => {
  const container = await open({ ...withThread(), invitable: [bob] });
  await click(button(container, 'Обсуждение'));
  const thread = byTestId(container, 'thread-panel')!;
  type(field(thread, 'chat.threadMessagePlaceholder'), '@');
  expect(hints(container)?.slice(0, 2)).toEqual(['@alice', '@bob']);
});

it('подсказка по «@» предлагает @team и @here и поясняет, к кому они', async () => {
  const container = await open({ ...withThread(), invitable: [bob] });
  const input = chatInput(container);
  type(input, '@');
  // Последними: Enter сразу после «@» не должен звать всю команду.
  expect(hints(container)).toEqual(['@alice', '@bob', '@teamchat.toTeam', '@herechat.toHere']);
  type(input, '@HE');
  expect(hints(container)).toEqual(['@herechat.toHere']);
  type(input, '@te');
  keyDown(input, 'Enter');
  expect(input.value).toBe('@team ');
  // И в нити.
  await click(button(container, 'Обсуждение'));
  type(field(byTestId(container, 'thread-panel')!, 'chat.threadMessagePlaceholder'), '@t');
  expect(hints(container)).toEqual(['@teamchat.toTeam']);
});

it('в чате проекта настроек подсказка говорит, что @team — к админам', async () => {
  const container = await open({ is_private: true });
  type(chatInput(container), '@t');
  expect(hints(container)).toEqual(['@teamchat.toAdmins']);
});

describe('общий чат', () => {
  const dialog = () => document.querySelector('[role="dialog"]')!;
  const person = (name: string) =>
    [...dialog().querySelectorAll('[data-testid="chat-person"]')].find((p) => p.textContent?.includes(name))!;

  it('любой, кто пишет в чате, зовёт в него кнопкой «Поделиться»', async () => {
    const container = await open({ created_by_id: 2, participants: [alice, bob], invitable: [{ ...coder, id: 3 }] });
    await click(button(container, 'chat.share'));
    await press(person('coder'), 'chat.invite');
    expect(http.post).toHaveBeenCalledWith('/chats/42/members', { user_id: 3 });
    // Чат перечитан: позванный — уже среди участников.
    expect(loadChatDetail).toHaveBeenCalledTimes(2);
  });

  it('кто в чат не пишет, видит участников, но никого не зовёт', async () => {
    const container = await open({ created_by_id: 2, participants: [bob], read_only: 'not_invited' });
    expect(button(container, 'chat.share')).toBeUndefined();
    await click(button(container, 'chat.participants'));
    expect(person('bob')).toBeDefined();
    expect(byTestId(dialog(), 'invitable')).toBeNull();
  });

  it('позванный может выйти из чата, а других не убирает', async () => {
    const carol = { id: 3, name: 'carol', kind: 'human' };
    const container = await open({ created_by_id: 2, participants: [alice, bob, carol] });
    await click(button(container, 'chat.share'));
    expect(person('bob').textContent).toContain('chat.author');
    expect(person('carol').querySelector('button')).toBeNull();
    await press(person('alice'), 'chat.leave');
    expect(http.delete).not.toHaveBeenCalled();
    await press([...document.querySelectorAll('[role="dialog"]')].at(-1)!, 'chat.leave');
    expect(http.delete).toHaveBeenCalledWith('/chats/42/members/1');
  });

  it('владелец может убрать позванного из чата', async () => {
    const container = await open({ participants: [alice, bob] });
    await click(button(container, 'chat.share'));
    expect(person('alice').querySelector('button')).toBeNull();
    await press(person('bob'), 'chat.removeMember');
    expect(http.delete).toHaveBeenCalledWith('/chats/42/members/2');
  });

  it('в чужом чате вместо поля ввода сказано, кого попросить позвать', async () => {
    const container = await open({ created_by_id: 2, participants: [bob], read_only: 'not_invited' });
    expect(container.querySelector('textarea')).toBeNull();
    expect(byTestId(container, 'read-only')?.textContent).toBe('chat.readOnlyNotInvited bob');
  });

  it('в замороженном чате сказано, почему в него нельзя писать', async () => {
    const container = await open({ created_by_id: 2, participants: [bob], frozen: true, read_only: 'chat_frozen' });
    expect(container.querySelector('textarea')).toBeNull();
    expect(byTestId(container, 'read-only')?.textContent).toBe('chat.readOnlyFrozen bob');
  });

  it.each([
    ['project_frozen', 'sessions.projectFrozen'],
    ['deactivated', 'chat.readOnlyDeactivated'],
    ['not_in_team', 'chat.readOnlyNotInTeam'],
  ])('человек видит, почему не пишет в чат (%s)', async (read_only, text) => {
    const container = await open({ created_by_id: 1, participants: [alice], read_only });
    expect(byTestId(container, 'read-only')?.textContent).toBe(`${text} alice`);
  });

  it('ссылка из пункта плана открывает и чужой чат', async () => {
    const foreign = { ...withThread(), created_by_id: 2, participants: [bob], read_only: 'not_invited' };
    const container = await open(foreign, 42, '#msg-20');
    expect(byTestId(container, 'thread-panel')?.textContent).toContain('Что падает?');
    expect(container.querySelector('textarea')).toBeNull();
  });
});

describe('архив чата', () => {
  const archived = { state: 'CLOSED', read_only: 'archived' };
  const manage = ['chat.toArchive', 'chat.restore', 'chat.remove'];
  const offered = (container: Element) => manage.filter((label) => button(container, label));

  it('владелец чата или админ убирает его в архив', async () => {
    await click(button(await open(), 'chat.toArchive'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/archive', {});
    unmountAll();
    viewer.is_super_user = true;
    expect(offered(await open({ created_by_id: 2 }))).toEqual(['chat.toArchive']);
  });

  it('владелец или админ возвращает чат из архива', async () => {
    await click(button(await open(archived), 'chat.restore'));
    expect(http.post).toHaveBeenCalledWith('/chats/42/restore', {});
    unmountAll();
    viewer.is_super_user = true;
    expect(offered(await open({ ...archived, created_by_id: 2 }))).toEqual(['chat.restore', 'chat.remove']);
  });

  it('владелец или админ удаляет архивный чат навсегда, подтвердив это', async () => {
    await click(button(await open(archived), 'chat.remove'));
    expect(http.delete).not.toHaveBeenCalled();
    await press(document.querySelector('[role="dialog"]')!, 'chat.remove');
    expect(http.delete).toHaveBeenCalledWith('/chats/42');
  });

  it('позванный участник чат не архивирует, не возвращает и не удаляет', async () => {
    expect(offered(await open({ created_by_id: 2 }))).toEqual([]);
    unmountAll();
    expect(offered(await open({ created_by_id: 2, ...archived }))).toEqual([]);
  });

  it('замороженный чат архивирует, возвращает и удаляет только админ', async () => {
    const frozen = { frozen: true, read_only: 'chat_frozen' };
    expect(offered(await open(frozen))).toEqual([]);
    unmountAll();
    viewer.is_super_user = true;
    expect(offered(await open(frozen))).toEqual(['chat.toArchive']);
  });

  it('страница удалённого чата возвращает к списку чатов', async () => {
    const container = await open();
    vi.mocked(loadChatDetail).mockRejectedValue({ response: { status: 404 } });
    await emit({ type: 'chat', action: 'session_deleted', chat_id: 42 });
    expect(byTestId(container, 'chat-list-route')).not.toBeNull();
  });
});

describe('планы чата', () => {
  /** Планы, которые отдаёт ядро. */
  let plans: Plan[];
  const panel = (container: Element) => byTestId(container, 'plans-panel');
  const titles = (within: ParentNode) =>
    [...within.querySelectorAll('[data-testid="plan"] h3')].map((h) => h.textContent);
  /** К каким сообщениям прокрутилась лента: jsdom сам этого не умеет. */
  let shown: string[];

  beforeEach(() => {
    plans = [plan(1, 'Вход')];
    vi.mocked(http.get).mockImplementation(async (url) => ({ data: url === '/plans' ? plans : [] }));
    shown = [];
    Element.prototype.scrollIntoView = function () {
      shown.push(this.id);
    };
  });
  afterEach(() => {
    delete (Element.prototype as Partial<Element>).scrollIntoView;
  });

  it('план виден справа в чате, где его создали или дополняли', async () => {
    const container = await open(withThread());
    expect(http.get).toHaveBeenCalledWith('/plans', { params: { chat: 42 } });
    expect(titles(panel(container)!)).toEqual(['Вход']);
  });

  it('закрытые планы в чате свёрнуты', async () => {
    plans = [plan(1, 'Вход'), plan(2, 'Готовый', { state: 'done' }), plan(3, 'Лишний', { state: 'cancelled' })];
    const container = await open(withThread());
    const closed = byTestId(container, 'closed-plans') as HTMLDetailsElement;
    expect(closed.open).toBe(false);
    expect(titles(closed)).toEqual(['Готовый', 'Лишний']);
    expect(titles(panel(container)!)[0]).toBe('Вход');
  });

  it('пока планов в чате нет, панель подсказывает попросить бота', async () => {
    plans = [];
    const container = await open(withThread());
    expect(panel(container)!.textContent).toContain('plans.emptyChat');
  });

  it('в чате нельзя создать план', async () => {
    plans = [];
    const container = await open(withThread());
    // Кнопка одна — закрыть панель на узком экране.
    const labels = [...panel(container)!.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'));
    expect(labels).toEqual(['plans.close']);
  });

  it('изменение плана видно в открытом чате сразу', async () => {
    const container = await open(withThread());
    vi.mocked(loadChatDetail).mockClear();
    plans = [plan(1, 'Вход и выход')];
    await emit({ type: 'chat', action: 'plan_changed', chat_id: 42 });
    expect(titles(panel(container)!)).toEqual(['Вход и выход']);
    // План — не часть чата: переписку ради него не перечитываем.
    expect(loadChatDetail).not.toHaveBeenCalled();
  });

  it('открытая нить закрывает собой планы, после неё они возвращаются', async () => {
    const container = await open(withThread());
    await click(button(container, 'Обсуждение'));
    expect(byTestId(container, 'thread-panel')).not.toBeNull();
    expect(panel(container)).toBeNull();
    await click(button(container, 'chat.closeThread'));
    expect(titles(panel(container)!)).toEqual(['Вход']);
  });

  it('на телефоне планы открываются кнопкой поверх чата', async () => {
    const container = await open(withThread());
    // Ширину экрана jsdom не знает: `hidden` прячет панель только на узком.
    expect(panel(container)!.classList).toContain('hidden');
    expect(panel(container)!.classList).toContain('lg:flex');
    await click(button(container.querySelector('header')!, 'plans.title'));
    expect(panel(container)!.classList).not.toContain('hidden');
    expect(panel(container)!.classList).toContain('absolute');
    await click(button(container, 'plans.close'));
    expect(panel(container)!.classList).toContain('hidden');
  });

  it('ссылка у пункта открывает чат на сообщении, из которого он появился', async () => {
    plans = [plan(1, 'Вход', { items: [planItem(11, 'SSO', { message_id: 5 })] })];
    const container = await open(withThread());
    const link = byTestId(container, 'plan-item')!.querySelector('a')!;
    await click(button(container.querySelector('header')!, 'plans.title'));
    await click(link);
    expect(shown).toEqual(['msg-5']);
    // На телефоне панель закрывала чат — теперь его видно.
    expect(panel(container)!.classList).toContain('hidden');
    // Второй раз — тоже.
    await click(link);
    expect(shown).toEqual(['msg-5', 'msg-5']);
  });

  it('ссылка у пункта, появившегося в нити, открывает эту нить', async () => {
    plans = [plan(1, 'Вход', { items: [planItem(11, 'SSO', { message_id: 20 })] })];
    const container = await open(withThread());
    await click(byTestId(container, 'plan-item')!.querySelector('a')!);
    const thread = byTestId(container, 'thread-panel')!;
    expect(thread.textContent).toContain('Что падает?');
    expect(shown).toEqual(['msg-20']);
    // Нить открыли снова сами — она показывает конец, а не прежнее сообщение.
    await click(button(thread, 'chat.closeThread'));
    await click(button(container, 'Обсуждение'));
    expect(shown).toEqual(['msg-20']);
  });

  it('чат открывается по ссылке на сообщение с другой страницы', async () => {
    const container = await open(withThread(), 42, '#msg-20');
    expect(byTestId(container, 'thread-panel')?.textContent).toContain('Что падает?');
    expect(shown).toEqual(['msg-20']);
  });

  it('отменённый план уходит из открытых сразу', async () => {
    const container = await open(withThread());
    await press(container, 'plans.cancel');
    plans = [plan(1, 'Вход', { state: 'cancelled', cancelled_by: 'alice', can_cancel: false })];
    await press(document.querySelector('[role="dialog"]')!, 'plans.cancel');
    expect(http.post).toHaveBeenCalledWith('/plans/1/cancel', {});
    expect(titles(byTestId(container, 'closed-plans')!)).toEqual(['Вход']);
  });
});

describe('задачи по расписанию', () => {
  const panel = (container: Element) => byTestId(container, 'plans-panel')!;
  const titles = (within: ParentNode) =>
    [...within.querySelectorAll('[data-testid="scheduled-task"] h3')].map((h) => h.textContent);
  const withTasks = () => ({
    ...withThread(),
    scheduled: [scheduledTask(1, 'Сайт'), scheduledTask(2, 'Сводка')],
  });

  beforeEach(() => {
    vi.mocked(http.get).mockResolvedValue({ data: [] });
  });
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it('справа от чата видны его задачи', async () => {
    expect(titles(panel(await open(withTasks())))).toEqual(['Сайт', 'Сводка']);
    expect(panel(await open(withThread())).textContent).not.toContain('schedule.title');
  });

  it('в шапке чата видно, сколько в нём задач', async () => {
    const count = (container: Element) => byTestId(container, 'tasks-count');
    expect(count(await open(withTasks()))!.textContent).toBe('2');
    expect(count(await open(withThread()))).toBeNull();
  });

  it('число задач в шапке открывает их список, даже если его место заняла нить', async () => {
    const container = await open(withTasks());
    await click(button(container, 'Обсуждение'));
    expect(byTestId(container, 'plans-panel')).toBeNull();
    await click(byTestId(container, 'tasks-count')!);
    expect(titles(panel(container))).toEqual(['Сайт', 'Сводка']);
    expect(panel(container).classList).not.toContain('hidden');
  });

  it('из списка задач открывается нить задачи', async () => {
    const container = await open(withTasks());
    await press(container, 'schedule.thread');
    expect(byTestId(container, 'thread-panel')!.textContent).toContain('Что падает?');
  });

  it('отмену задачи видно в открытом чате сразу', async () => {
    const container = await open(withTasks());
    vi.mocked(loadChatDetail).mockClear();
    await emit({ type: 'chat', action: 'schedule_changed', chat_id: 42 });
    expect(loadChatDetail).toHaveBeenCalledWith(42);
    expect(titles(panel(container))).toHaveLength(2);
  });

  it('тот, кто в чате не пишет, отменить задачу не может', async () => {
    const container = await open({ ...withTasks(), read_only: 'not_invited' });
    expect(titles(panel(container))).toEqual(['Сайт', 'Сводка']);
    expect(button(container, 'schedule.cancel')).toBeUndefined();
  });

  it('сообщение по расписанию помечено', async () => {
    const container = await open({
      messages: [msg(5, 'задача'), msg(6, 'Проверь сайт', { scheduled: true })],
    });
    const marked = [...container.querySelectorAll('[data-testid="scheduled"]')];
    expect(marked.map((m) => m.closest('[data-testid="message"]')!.id)).toEqual(['msg-6']);
  });

  it('отчёт ведёт в нить своей задачи', async () => {
    const chat = withThread();
    // От одной просьбы — две задачи: нитей у сообщения две.
    chat.threads.push({
      ...chat.threads[0],
      id: 10,
      messages: [msg(21, 'Проверь сайт', { title: 'Сайт' })],
    });
    chat.messages.push(msg(30, 'Всё хорошо', { thread_of_id: 5, report_thread_id: 10 }));
    const container = await open(chat);
    await click(button(container, 'chat.fromThread: Сайт'));
    expect(byTestId(container, 'thread-panel')!.textContent).toContain('Проверь сайт');
  });

  it('с сообщением и с началом нити уходит часовой пояс человека', async () => {
    vi.stubEnv('TZ', 'Asia/Tokyo');
    const container = await open(withThread());
    type(field(container, 'chat.messagePlaceholder'), 'завтра в 9 напомни');
    await click(button(container, 'chat.send') ?? field(container, 'chat.send'));
    await click(button(container, 'chat.startThread'));
    type(field(container, 'chat.threadTitlePlaceholder'), 'Нить');
    type(field(container, 'chat.firstMessagePlaceholder'), 'текст');
    await click(container.querySelector('form button[type="submit"]')!);
    const sent = vi.mocked(http.post).mock.calls;
    const bodyTo = (url: string) => sent.find(([to]) => to === url)![1];
    expect(bodyTo('/chats/42/messages')).toMatchObject({ utc_offset: 540 });
    expect(bodyTo('/messages/5/thread')).toMatchObject({ utc_offset: 540 });
  });
});
