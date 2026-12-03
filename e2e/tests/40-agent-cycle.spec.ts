import { readFileSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';
import { PROJECT_GIT_URL, api } from './lib/stand';
import { agentReply, as, card, messages, replyTo, send } from './lib/ui';

// Рабочий цикл агентов через веб-клиент: alice и bob — два браузера на одном
// стенде. Шаги идут по очереди и продолжают друг друга: сессия из первого
// шага — чат для остальных. Станцию ws-1 сид отдаёт alice (bob — гость в
// docs/), ws-2 свободна. Описание — e2e/README.md.
test.describe.configure({ mode: 'serial' });

const WS = 'ws-1';
const SESSION_TITLE = 'e2e: mobx-model-ui';
const TEAM = `e2e-team-${Date.now()}`;

let chatPath = '';

function fixture(name: string): any {
  return JSON.parse(readFileSync(new URL(`../fixtures/${name}`, import.meta.url), 'utf8'));
}

async function inSession(page: Page) {
  test.skip(!chatPath, 'нет сессии из первого шага');
  await page.goto(chatPath);
}

/** Карточка станции на странице станций. */
async function station(page: Page, ws = WS) {
  await page.goto('/workstations');
  return card(page, new RegExp(`^${ws}\\b`));
}

test('session: alice opens a session by the project — no station to choose', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await alice.goto('/sessions');
  await alice.locator('header select').selectOption({ label: PROJECT_GIT_URL });
  // Станцию сессия не выбирает: на странице только название сессии.
  await expect(alice.locator('select').filter({ hasText: 'ws-' })).toHaveCount(0);
  await alice.getByPlaceholder('Название сессии').fill(SESSION_TITLE);
  await alice.getByRole('button', { name: 'Открыть сессию' }).click();
  await expect(alice).toHaveURL(/\/chat\/\d+/);
  chatPath = new URL(alice.url()).pathname;
});

test('stations: one list with holder, guest and description; files open from the station', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const ws1 = await station(alice);
  await expect(alice.getByRole('heading', { level: 3 })).toHaveCount(1);
  await expect(ws1).toContainText('Держатель @alice');
  await expect(ws1).toContainText('Гость @bob — /work/project/docs');
  await expect(ws1).toContainText('backend');
  await expect(card(alice, /^ws-2\b/)).toContainText('Свободна');

  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await expect(alice).toHaveURL(/\/files\?ws=\d+/);
  await expect(alice.locator('select').first()).toHaveValue(/\d+/);
});

test('agent (ollama): bob asks @alice, the agent answers as alice live in the chat', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice что за проект?');

  // Ответ приходит по websocket (Centrifugo) — без перезагрузки страницы.
  const reply = agentReply(bob).filter({ has: bob.getByTestId('artifact') }).first();
  await expect(reply).toBeVisible({ timeout: 10 * 60_000 });
  await expect(reply).not.toContainText('Ошибка:');
});

test('agent: a message without @alice does not wake the agent', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  // Чат загружен — виден ответ агента из прошлого шага; считаем ответы после этого.
  await expect(agentReply(bob).first()).toBeVisible();
  const before = await agentReply(bob).count();
  await send(bob, 'заметка без упоминания');
  // Агент молчит: за 20 с новых сообщений от его имени нет.
  await bob.waitForTimeout(20_000);
  await expect(agentReply(bob)).toHaveCount(before);
});

test('team: bob adds a mock LLM and builds a two-agent set in the editor', async ({ browser }) => {
  test.skip(!chatPath, 'нет сессии из первого шага');
  const bob = await as(browser, 'bob');

  // LLM-подключение — через страницу «LLM».
  const conn = fixture('mock-llm-connection.json');
  await bob.goto('/config/llms');
  await bob.getByPlaceholder('Название').fill(conn.name);
  await bob.getByPlaceholder('URL API (…/v1)').fill(conn.api_url);
  await bob.getByPlaceholder('Модель').fill(conn.model_name);
  await bob.getByRole('button', { name: 'Создать подключение' }).click();
  await expect(bob.getByText('Не удалось')).toHaveCount(0);

  // Набор — в редакторе: корневой агент (слушает alice, держит станцию) и
  // дочерний агент docs (слушает bob, гость станции).
  await bob.goto('/config/agent-sets');
  await bob.getByPlaceholder('Имя нового набора').fill(TEAM);
  await bob.getByRole('button', { name: 'Создать набор' }).click();
  await expect(bob.getByText('Набор создан')).toBeVisible();
  await card(bob, new RegExp(`^${TEAM}`)).getByRole('button', { name: 'Редактировать' }).click();

  const team = fixture('team.json');
  const folders = bob.getByPlaceholder('папка агента (путь в проекте)');
  for (const [i, agent] of team.agents.entries()) {
    await bob.getByRole('button', { name: '+ Агент' }).click();
    await folders.nth(i).fill(agent.name);
    // Карточка агента — ближайший предок с полем правил.
    const form = folders.nth(i).locator('xpath=ancestor::*[.//textarea[@placeholder="Правила агента"]][1]');
    if (agent.parent) {
      await form.locator('select').filter({ hasText: '— нет родителя —' }).selectOption({ label: agent.parent });
    }
    await form.locator('select[title="Подключение к LLM"]').selectOption({ label: conn.name });
    await form.locator('select[title^="Пользователь чата"]').selectOption({ label: `@${agent.listen}` });
    await form.getByPlaceholder('Правила агента').fill(agent.rules);
    for (const tool of agent.tools) {
      await form.getByPlaceholder('имя инструмента').fill(tool);
      await form.getByRole('button', { name: 'Добавить' }).click();
      // Чип инструмента: имя и «×» (title «Удалить инструмент»).
      const chip = form.locator('span', { has: bob.locator('button[title="Удалить инструмент"]'), hasText: tool });
      await expect(chip).toBeVisible();
    }
  }
  await bob.getByRole('button', { name: 'Сохранить набор' }).click();
  await expect(bob.getByText('Набор сохранён')).toBeVisible();

  // После перезагрузки набор на месте: два агента.
  await bob.reload();
  const saved = card(bob, new RegExp(`^${TEAM}`));
  await expect(saved).toContainText('Агентов: 2');
  for (const agent of team.agents) await expect(saved).toContainText(agent.name);

  // Привязки набора к проекту в веб-клиенте нет — через API.
  const set = (await api<any[]>('bob', 'GET', '/agent-sets')).find((s) => s.name === TEAM);
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.git_url === PROJECT_GIT_URL);
  await api('bob', 'POST', `/projects/${project.id}/agent-set`, { agent_set_id: set.id });
});

test('station: alice’s agent releases ws-1, takes it again, sets up the project and describes it', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);

  // Отпустить: станция свободна, гостей нет, описание сида на месте.
  await send(bob, `@alice отпусти станцию ${WS}`);
  await expect(agentReply(bob, /Готово \(e2e mock\).*отпущена/s)).toBeVisible({ timeout: 2 * 60_000 });
  let ws1 = await station(bob);
  await expect(ws1).toContainText('Свободна');
  await expect(ws1).not.toContainText('Гость');
  await expect(ws1).toContainText('backend');

  // Занять снова и поставить проект (git-клон по SSH от root станции).
  await inSession(bob);
  await send(bob, `@alice займи станцию ${WS}`);
  await expect(agentReply(bob, `Станция ${WS} твоя`)).toBeVisible({ timeout: 2 * 60_000 });
  await send(bob, `@alice поставь проект на ${WS}`);
  // Вывод ls многострочный: README.md — не в первой строке, отсюда флаг s.
  await expect(agentReply(bob, /Готово \(e2e mock\).*README/s).last()).toBeVisible({ timeout: 3 * 60_000 });
  await send(bob, `@alice опиши станцию ${WS}`);
  await expect(agentReply(bob, `Описание станции ${WS} записано`)).toBeVisible({ timeout: 2 * 60_000 });

  ws1 = await station(bob);
  await expect(ws1).toContainText('Держатель @alice');
  await expect(ws1).toContainText('mobx-model-ui в /work/project (e2e)');

  // «Файлы» со станции: склонированный проект, README.md открывается.
  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await bob.getByRole('button', { name: 'README.md' }).click();
  await expect(bob.getByText(/mobx-model-ui/i).last()).toBeVisible();
});

test('work: the agent runs a command on its station — the file shows in Files and Changes', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice создай файл');

  // Шаг агента — команда на станции в чате, вывод — в «▸ скрытое»; затем финальный ответ.
  await expect(agentReply(bob, `${WS}$ echo e2e-content > project/e2e-created.txt`)).toBeVisible({
    timeout: 2 * 60_000,
  });
  await expect(agentReply(bob, /Готово \(e2e mock\)/).last()).toBeVisible({ timeout: 2 * 60_000 });

  // «Изменения» станции: новый файл против основной ветки.
  let ws1 = await station(bob);
  await ws1.getByRole('link', { name: 'Изменения' }).click();
  await expect(bob.getByText('e2e-created.txt').first()).toBeVisible();
  await expect(bob.getByText('e2e-content').first()).toBeVisible();

  // «Файлы»: файл в дереве станции, содержимое открывается.
  ws1 = await station(bob);
  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await bob.getByRole('button', { name: 'e2e-created.txt' }).click();
  await expect(bob.getByText('e2e-content').last()).toBeVisible();
});

test('work: a command outside the tool list is refused, the agent sees why', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice запусти curl');
  await expect(agentReply(bob, 'Команда отклонена: `curl`').last()).toBeVisible({ timeout: 2 * 60_000 });
});

test('guest: alice’s agent lets bob into docs/ — bob’s agent cannot write outside it', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice пусти bob');

  // Приглашение — сообщение агента alice с упоминанием bob: оно будит агента
  // bob, тот пишет в ../outside.txt — запись падает в mount namespace станции.
  await expect(agentReply(bob, `@bob пускаю тебя на станцию ${WS}`)).toBeVisible({ timeout: 2 * 60_000 });
  await expect(agentReply(bob, /Готово \(e2e mock\).*Read-only file system/s, 'bob')).toBeVisible({
    timeout: 2 * 60_000,
  });
  const ws1 = await station(bob);
  await expect(ws1).toContainText('Гость @bob — /work/project/docs');
  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await expect(bob.getByRole('button', { name: 'README.md' })).toBeVisible();
  await expect(bob.getByRole('button', { name: 'outside.txt' })).toHaveCount(0);
});

test('agents talk through the chat: alice’s agent asks @bob, bob’s agent answers', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice спроси bob');

  // Агент alice упоминает @bob — это будит агента bob, ответ от имени bob.
  await expect(agentReply(bob, '@bob проверь, пожалуйста (e2e)')).toBeVisible({ timeout: 2 * 60_000 });
  await expect(agentReply(bob, /Готово \(e2e mock\).*проверь, пожалуйста/s, 'bob')).toBeVisible({
    timeout: 2 * 60_000,
  });
});

test('ask_human: the agent asks in the chat, bob answers, the agent finishes', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice e2e: выкати прод');

  // Вопрос агента — обычное сообщение, без служебных строк.
  const question = agentReply(bob, 'Разрешить деплой на прод?');
  await expect(question).toBeVisible({ timeout: 2 * 60_000 });
  await expect(bob.getByText(/Request ID|WAITING_FOR_HUMAN/)).toHaveCount(0);

  // bob не привязан к агенту alice, но его ответ на вопрос возобновляет агента.
  await replyTo(bob, question, 'да, катим');
  await expect(agentReply(bob, /Готово \(e2e mock\).*да, катим/s)).toBeVisible({ timeout: 2 * 60_000 });
});

test('thread: in a thread started by alice the agent answers every message', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await inSession(alice);
  await bob.goto(chatPath);

  // alice начинает нить от сообщения bob; своё сообщение агента не будит.
  await messages(alice, 'заметка без упоминания').getByRole('button', { name: '↳ начать нить' }).click();
  await alice.getByPlaceholder('Заголовок нити').fill('Обсуждение заметки');
  await alice.getByPlaceholder('Первое сообщение нити').fill('давай обсудим');
  await alice.getByRole('button', { name: 'Начать', exact: true }).click();

  // bob пишет в нить без упоминания — агент alice отвечает в этой же нити.
  await bob.getByRole('button', { name: '▸ Обсуждение заметки' }).click();
  await bob.getByPlaceholder('Сообщение в нить…').fill('а что с тестами?');
  await bob.getByPlaceholder('Сообщение в нить…').press('Enter');
  await expect(agentReply(bob, /Готово \(e2e mock\).*а что с тестами/s)).toBeVisible({ timeout: 2 * 60_000 });
});

test('hand over: alice’s agent hands ws-1 to bob — the list shows bob as holder', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@alice передай станцию bob');

  // Передача — сообщение агента alice с упоминанием нового держателя.
  await expect(agentReply(bob, `@bob передаю тебе станцию ${WS}. продолжи e2e`)).toBeVisible({
    timeout: 2 * 60_000,
  });
  const ws1 = await station(bob);
  await expect(ws1).toContainText('Держатель @bob');
  // Гость стал держателем — гостем он больше не числится.
  await expect(ws1).not.toContainText('Гость @bob');
});
