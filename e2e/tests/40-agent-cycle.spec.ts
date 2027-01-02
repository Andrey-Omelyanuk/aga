import { readFileSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';
import { ADMIN_BOT, onStation, PROJECT } from './lib/stand';
import {
  agentReply,
  as,
  chatRow,
  composer,
  messages,
  openProjectChats,
  openProjectFolder,
  openSpace,
  openStep,
  openTechDetails,
  openUser,
  replyTo,
  send,
  sidebar,
  threadLink,
  userDetails,
  userRow,
} from './lib/ui';

// Рабочий цикл агентов через веб-клиент: alice и bob — два браузера на одном
// стенде. Шаги идут по очереди и продолжают друг друга: сессия — чат для
// остальных. Проект ведёт команда ollama (bob — глобальный админ — её создал,
// alice и боты `*-lite` — члены; ролей в команде нет); агент alice — её замена,
// в сиде выключен; станции готовит бот-админ: ставит проект, а код в нём пишет бот
// команды. Станции ws-1 и ws-2 — с описаниями, без держателя и гостей.
// Описание — e2e/README.md.
test.describe.configure({ mode: 'serial' });

const WS = 'ws-1';
/** Бот команды проекта: код пишет он, а не бот-админ. */
const TEAM_BOT = 'reviewer-lite';

let chatPath = '';

function fixture(name: string): any {
  return JSON.parse(readFileSync(new URL(`../fixtures/${name}`, import.meta.url), 'utf8'));
}

async function inSession(page: Page) {
  test.skip(!chatPath, 'нет сессии из первого шага');
  await page.goto(chatPath);
}

/** Строка команды в левом списке страницы «Teams». */
function teamRow(page: Page, name: string) {
  return page.getByTestId('team').filter({ hasText: new RegExp(`\\b${name}\\b`) });
}

/** Детали выбранной команды справа. */
function teamDetails(page: Page) {
  return page.locator('[data-testid^="team-details-"]');
}

/** «Изменения» станции ws-1. */
async function openChanges(page: Page) {
  const ws1 = await openSpace(page, WS);
  await ws1.getByRole('link', { name: 'Изменения' }).click();
}

test('team: bob, the admin, adds reviewer-lite to team opencode — the history shows it; alice only looks', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await bob.goto('/config/teams');
  await teamRow(bob, 'opencode').click();
  const details = teamDetails(bob);
  await details.getByLabel('— добавить пользователя —').selectOption({ label: '@reviewer-lite' });
  await details.getByRole('button', { name: 'Добавить', exact: true }).click();
  await expect(bob.getByText('Пользователь добавлен')).toBeVisible();
  // Детали выбранной команды: reviewer-lite добавлен (ролей нет), проект на месте.
  await expect(details).toContainText('@reviewer-lite');
  await expect(details).not.toContainText('участник');
  await expect(details).toContainText('tasks');
  await expect(bob.getByTestId('team-history')).toContainText('@bob добавил @reviewer-lite');

  // Поиск по участнику и по проекту находит команду.
  const search = bob.getByPlaceholder('Поиск по участнику или проекту');
  await search.fill('reviewer-lite');
  await expect(teamRow(bob, 'opencode')).toBeVisible();
  await search.fill('tasks');
  await expect(teamRow(bob, 'opencode')).toBeVisible();
  await search.fill('');

  // Участник команды не создаёт команд и не правит состав — только смотрит.
  const alice = await as(browser, 'alice');
  await alice.goto('/config/teams');
  await expect(alice.getByRole('button', { name: 'Создать команду' })).toHaveCount(0);
  await teamRow(alice, 'opencode').click();
  const aliceDetails = teamDetails(alice);
  await expect(aliceDetails.getByRole('button', { name: 'Добавить', exact: true })).toHaveCount(0);
  await expect(alice.getByTestId('team-history')).toContainText('@bob добавил @reviewer-lite');
});

test('users: bob, the admin, creates a bot — marked with the bot icon; alice cannot', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await bob.goto('/config/users');
  await bob.getByLabel('Имя нового бота').fill('e2e-bot');
  await bob.getByRole('button', { name: 'Завести бота' }).click();
  await expect(bob.getByText('Бот заведён')).toBeVisible();
  const bot = bob.getByTestId('user').filter({ hasText: 'e2e-bot' });
  await expect(bot.getByRole('img', { name: 'бот' })).toBeVisible();
  // Сид: backend-lite — тоже бот, alice — человек.
  await expect(bob.getByTestId('user').filter({ hasText: 'backend-lite' }).getByRole('img', { name: 'бот' })).toBeVisible();
  await expect(bob.getByTestId('user').filter({ hasText: 'alice' }).getByRole('img', { name: 'бот' })).toHaveCount(0);

  const alice = await as(browser, 'alice');
  await alice.goto('/config/users');
  await expect(alice.getByText('e2e-bot')).toBeVisible();
  await expect(alice.getByRole('button', { name: 'Завести бота' })).toHaveCount(0);
  await expect(alice.getByRole('button', { name: 'Деактивировать' })).toHaveCount(0);
});

test('users: alice turns on her stand-in agent in her details; she has no switch on a bot agent', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  const alice = await as(browser, 'alice');
  const details = await openUser(alice, 'alice');
  await expect(details).toContainText('выключен');
  // Агент на ней уже есть, к другим не привязать — кнопки привязки у alice нет.
  await expect(alice.getByRole('button', { name: 'Привязать агента' })).toHaveCount(0);
  await details.getByRole('button', { name: 'Включить' }).click();
  await expect(details).toContainText('включён');

  // Чужой агент: у агента backend-lite выключателя для alice нет.
  await userRow(alice, 'backend-lite').click();
  await expect(userDetails(alice)).toContainText('backend-lite');
  await expect(
    userDetails(alice).getByRole('button', { name: /Включить|Выключить/ }),
  ).toHaveCount(0);

  const bobDetails = await openUser(bob, 'alice');
  await expect(bobDetails).toContainText('включён');
});

test('projects: site keeps its git in core, a new project has none; only the admin manages git', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  // Слева список, справа — настройки выбранного по вкладкам.
  await bob.goto('/config/projects');
  await bob.getByTestId('project-row-1').click();
  const site = bob.getByTestId('project-1');
  await expect(site).toContainText(PROJECT);
  await site.getByRole('button', { name: 'Git', exact: true }).click();
  await expect(site).toContainText('/git/1.git');
  await expect(site).toContainText('git@example.com:site.git');
  // Новый проект — без git, пока админ его не заведёт.
  await bob.getByLabel('Имя проекта').fill('e2e-notes');
  await bob.getByLabel('Команда нового проекта').selectOption({ label: 'ollama' });
  await bob.getByRole('button', { name: 'Добавить проект' }).click();
  // id нового проекта зависит от того, сколько их в сиде: ищем по имени.
  const row = bob.locator('[data-testid^="project-row-"]').filter({ hasText: 'e2e-notes' });
  await row.click();
  const notes = bob.getByTestId((await row.getAttribute('data-testid'))!.replace('project-row-', 'project-'));
  await expect(notes).toContainText('e2e-notes');
  await notes.getByRole('button', { name: 'Git', exact: true }).click();
  await expect(notes).toContainText('нет — проект без git');
  await expect(notes.getByRole('button', { name: 'Завести git' })).toBeVisible();

  const alice = await as(browser, 'alice');
  await alice.goto('/config/projects/1/git');
  // Участнику путь в ядре и ветки не показаны сразу, но доступны.
  const path = alice.getByTestId('project-1').getByText('/git/1.git');
  await expect(path).toBeHidden();
  await openTechDetails(alice.getByTestId('project-1'));
  await expect(path).toBeVisible();
  await expect(alice.getByRole('button', { name: 'Завести git' })).toHaveCount(0);
  await expect(alice.getByRole('button', { name: 'Отправить во внешний' })).toHaveCount(0);
});

test('freeze: bob freezes tasks — it is marked, no session opens, nothing to delete; then unfreezes', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await bob.goto('/config/projects/2');
  const tasks = bob.getByTestId('project-2');
  await expect(tasks).toBeVisible();
  await expect(bob.getByRole('button', { name: /Удалить/ })).toHaveCount(0);
  // Заморозка — с подтверждением.
  await tasks.getByRole('button', { name: 'Заморозить' }).click();
  await bob.getByRole('dialog').getByRole('button', { name: 'Заморозить' }).click();
  await expect(tasks).toContainText('заморожен');

  const alice = await as(browser, 'alice');
  await openProjectChats(alice, 'tasks');
  const newChat = sidebar(alice).getByRole('button', { name: 'Новый чат', exact: true });
  await expect(newChat).toBeDisabled();
  await expect(newChat).toHaveAttribute('title', 'Проект заморожен — его можно только читать');

  await tasks.getByRole('button', { name: 'Разморозить' }).click();
  await expect(tasks).not.toContainText('заморожен');
  // Обе правки — в истории проекта, с автором.
  await tasks.getByRole('button', { name: 'История' }).click();
  await expect(tasks.getByTestId('project-history')).toContainText('@bob: заморозил проект');
  await expect(tasks.getByTestId('project-history')).toContainText('@bob: разморозил проект');
});

test('session: alice opens a session by the project — no station to choose', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await openProjectChats(alice, PROJECT);
  // Станцию сессия не выбирает: есть только выбор проекта.
  await expect(alice.locator('select').filter({ hasText: /ws-|space-/ })).toHaveCount(0);
  await sidebar(alice).getByRole('button', { name: 'Новый чат', exact: true }).click();
  await expect(alice).toHaveURL(/\/chat\/\d+/);
  chatPath = new URL(alice.url()).pathname;
});

test('stations: one read-only list with descriptions; files open from the station', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const ws1 = await openSpace(alice, WS);
  await expect(ws1).toContainText(PROJECT);
  await expect(ws1).not.toContainText('Держатель');
  await expect(ws1).not.toContainText('Гость');
  await expect(ws1.getByRole('button')).toHaveCount(0);

  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await expect(alice).toHaveURL(/\/files\?space=\d+/);
  // Страница файлов грузится лениво: сначала уходит список станций, где имя
  // станции тоже есть.
  await expect(ws1).toHaveCount(0);
  await expect(alice.getByRole('main').getByText('space-1', { exact: true }).first()).toBeVisible();
});

test('agent (ollama): bob asks @frontend-lite, the bot answers live in the chat', async ({ browser }) => {
  test.skip(!process.env.E2E_LLM_MODEL, 'нужна модель кластера: make llm-up, E2E_LLM_MODEL');
  // Боты команды ollama ходят в локальную модель без всякой настройки.
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, '@frontend-lite привет! Чем ты занимаешься?');

  // Ответ приходит по websocket (Centrifugo) — без перезагрузки страницы.
  const reply = agentReply(bob, undefined, 'frontend-lite').first();
  await expect(reply).toBeVisible({ timeout: 10 * 60_000 });
  await expect(reply).not.toContainText('Ошибка:');
});

test('agent: a message without @alice does not wake the agent', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  // Чат открыт — есть поле ввода; считаем ответы агента после этого. (Не
  // ответ агента из прошлого шага: тот идёт к настоящей LLM и без неё
  // пропускается — тогда сессия ещё пуста.)
  await expect(bob.getByPlaceholder('Введите сообщение...')).toBeVisible();
  const before = await agentReply(bob).count();
  await send(bob, 'заметка без упоминания');
  // Агент молчит: за 20 с новых сообщений от его имени нет.
  await bob.waitForTimeout(20_000);
  await expect(agentReply(bob)).toHaveCount(before);
});

test('agents: bob adds a mock LLM; alice and bob point their own agents at it', async ({ browser }) => {
  test.skip(!chatPath, 'нет сессии из первого шага');
  const bob = await as(browser, 'bob');
  const alice = await as(browser, 'alice');

  // LLM-подключение — через страницу «LLM» (правит только админ).
  const conn = fixture('mock-llm-connection.json');
  await bob.goto('/config/llms');
  await bob.getByPlaceholder('Название').fill(conn.name);
  await bob.getByPlaceholder('URL API (…/v1)').fill(conn.api_url);
  await bob.getByPlaceholder('Модель').fill(conn.model_name);
  await bob.getByRole('button', { name: 'Создать подключение' }).click();
  await expect(bob.getByText('Не удалось')).toHaveCount(0);

  // Агент на себе: bob привязывает его сам (агент alice — из сида).
  const bobDetails = await openUser(bob, 'bob');
  await bobDetails.getByRole('button', { name: 'Привязать агента' }).click();
  await expect(bob.getByText('Агент привязан')).toBeVisible();

  // Настройки своего агента каждый правит сам — админ агента человека не
  // настраивает.
  const { agents } = fixture('agents.json');
  for (const agent of agents) {
    const page = agent.user === 'bob' ? bob : alice;
    const details = await openUser(page, agent.user);
    await details.getByLabel('Подключение к LLM').selectOption({ label: conn.name });
    await details.getByLabel('Правила агента').fill(agent.rules);
    await details.getByRole('button', { name: 'Сохранить агента' }).click();
    await expect(page.getByText('Агент сохранён').last()).toBeVisible();
  }
  // Станции ведёт бот-админ сида: bob переводит его на mock. alice видит, кто он, но
  // ни назначить, ни снять его не может; агента человека не назначить никому.
  const appoint = { name: /бот(ом|а)-админ/ };
  const admin = await openUser(bob, ADMIN_BOT);
  await expect(admin).toContainText('бот-админ');
  await admin.getByLabel('Подключение к LLM').selectOption({ label: conn.name });
  await admin.getByRole('button', { name: 'Сохранить агента' }).click();
  await expect(bob.getByText('Агент сохранён').last()).toBeVisible();
  await expect(admin.getByRole('button', appoint)).toHaveCount(1);
  const seen = await openUser(alice, ADMIN_BOT);
  await expect(seen).toContainText('бот-админ');
  await expect(seen.getByRole('button', appoint)).toHaveCount(0);

  // Код пишет бот команды — он тоже на mock.
  const teamBot = await openUser(bob, TEAM_BOT);
  await teamBot.getByLabel('Подключение к LLM').selectOption({ label: conn.name });
  await teamBot.getByRole('button', { name: 'Сохранить агента' }).click();
  await expect(bob.getByText('Агент сохранён').last()).toBeVisible();

  // Агент alice у bob — только просмотр.
  await userRow(bob, 'alice').click();
  await expect(userDetails(bob)).toContainText('включён');
  await expect(userDetails(bob).getByRole('button', { name: 'Сохранить агента' })).toHaveCount(0);
  await expect(userDetails(bob).getByRole('button', appoint)).toHaveCount(0);

  // После перезагрузки агенты на месте.
  await bob.reload();
  for (const agent of agents) {
    await userRow(bob, agent.user).click();
    await expect(userDetails(bob)).toContainText('включён');
  }
});

test('station: the admin bot sets up the project on ws-1 and describes it', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);

  // От прошлого прогона на станции осталась копия с прежней историей git.
  onStation(WS, 'find /work/project -mindepth 1 -delete');
  await send(bob, `@${ADMIN_BOT} поставь проект на ${WS}`);
  const installed = agentReply(bob, `Проект «${PROJECT}» поставлен на ${WS}`, ADMIN_BOT).last();
  await expect(installed).toBeVisible({ timeout: 3 * 60_000 });
  await expect(installed).toContainText(TEAM_BOT);
  await send(bob, `@${ADMIN_BOT} опиши станцию ${WS}`);
  await expect(agentReply(bob, `Описание станции ${WS} записано`, ADMIN_BOT)).toBeVisible({ timeout: 2 * 60_000 });

  const ws1 = await openSpace(bob, WS);
  await expect(ws1).toContainText('site в /work/project (e2e)');
  await expect(ws1).not.toContainText('Держатель');

  // «Файлы» со станции: склонированный проект, README.md открывается.
  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await openProjectFolder(bob);
  await bob.getByRole('button', { name: 'README.md' }).click();
  await expect(bob.getByText(/Сайт-визитка/).last()).toBeVisible();
});

test('code: the admin bot cannot change the project it installed', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} исправь код`);
  await expect(agentReply(bob, /Read-only file system/, ADMIN_BOT).last()).toBeVisible({ timeout: 2 * 60_000 });
  expect(onStation(WS, 'ls /work/project')).not.toContain('hacked.txt');
});

test('work: the team bot runs a command in the installed project — the file shows in Files and Changes', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  // Папку ему отдельно не выдавали: её открыла установка проекта.
  await send(bob, `@${TEAM_BOT} создай файл`);

  // Шаг агента — команда на станции: свёрнута в блок, внутри — вывод; затем
  // финальный ответ.
  const step = await openStep(bob, `${WS}$ echo e2e-content > /work/project/e2e-created.txt`, TEAM_BOT);
  await expect(step.locator('pre')).toBeVisible();
  await expect(agentReply(bob, /Готово \(e2e mock\)/, TEAM_BOT).last()).toBeVisible({ timeout: 2 * 60_000 });

  // «Изменения» станции: новый файл против основной ветки.
  await openChanges(bob);
  await expect(bob.getByText('e2e-created.txt').first()).toBeVisible();
  await expect(bob.getByText('e2e-content').first()).toBeVisible();

  // «Файлы»: файл в дереве станции, содержимое открывается.
  const ws1 = await openSpace(bob, WS);
  await ws1.getByRole('link', { name: 'Файлы' }).click();
  await openProjectFolder(bob);
  await bob.getByRole('button', { name: 'e2e-created.txt' }).click();
  await expect(bob.getByText('e2e-content').last()).toBeVisible();
});

test('files: the admin bot puts a file into project files with aga — bob sees it, its address opens without login', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} положи файл`);
  await expect(agentReply(bob, /Готово \(e2e mock\).*записано: docs\/e2e\.md/s, ADMIN_BOT).last()).toBeVisible({
    timeout: 2 * 60_000,
  });

  // «Проекты»: файлы site → docs → e2e.md, ссылка — адрес с секретом.
  await bob.goto('/config/projects/1');
  const project = bob.getByTestId('project-1');
  await project.getByRole('button', { name: /Файлы проекта/ }).click();
  await project.getByRole('button', { name: /docs\// }).click();
  const link = project.getByRole('link', { name: 'e2e.md' });
  const href = await link.getAttribute('href');
  expect(href).toMatch(/\/f\/p1~[0-9a-f]{32}\/docs~[0-9a-f]{32}\/e2e\.md~[0-9a-f]{32}$/);

  // По адресу файл открывается без входа (новый контекст без сессии).
  const anon = await browser.newContext();
  const res = await anon.request.get(href!);
  expect(res.status()).toBe(200);
  expect(await res.text()).toContain('e2e-file');
  await anon.close();
});

test('files: alice attaches a file to a message — bob sees it at the message', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await inSession(alice);
  // Поле файла скрыто за кнопкой «Прикрепить» — берём само поле.
  await alice.locator('input[type="file"]').setInputFiles({
    name: 'notes.txt',
    mimeType: 'text/plain',
    buffer: Buffer.from('e2e-attachment'),
  });
  await expect(alice.getByTestId('pending-attachment')).toContainText('notes.txt');
  await composer(alice).getByRole('textbox').fill('заметки к задаче');
  await composer(alice).getByRole('button', { name: 'Отправить' }).click();

  const bob = await as(browser, 'bob');
  await inSession(bob);
  const file = messages(bob, 'заметки к задаче').getByTestId('message-file');
  await expect(file).toContainText('notes.txt');
  const anon = await browser.newContext();
  const res = await anon.request.get((await file.getAttribute('href'))!);
  expect(await res.text()).toBe('e2e-attachment');
  await anon.close();
});

/** Картинка, которую откроет браузер. */
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
);

test('media: bob attaches photos — the agent makes a video of them, it plays in the chat, a remark to its moment calls the agent', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  const photos = ['sea.png', 'sky.png'].map((name) => ({ name, mimeType: 'image/png', buffer: PNG }));
  await bob.locator('input[type="file"]').setInputFiles(photos);
  await composer(bob).getByRole('textbox').fill(`@${ADMIN_BOT} сделай ролик из этих фото`);
  await composer(bob).getByRole('button', { name: 'Отправить' }).click();

  // Фото видны в чате и открываются по клику.
  const request = messages(bob, 'сделай ролик из этих фото');
  const sky = request.getByRole('img', { name: 'sky.png' });
  await expect(sky).toBeVisible();
  await expect.poll(() => sky.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1);
  await sky.click();
  await expect(bob.getByRole('dialog').getByRole('img', { name: 'sky.png' })).toBeVisible();
  await bob.keyboard.press('Escape');

  // Агент скачал оба фото на станцию и прислал ролик в этот же чат.
  await expect(agentReply(bob, /Готово \(e2e mock\).*sea\.png.*sky\.png.*clip\.webm/s, ADMIN_BOT).last()).toBeVisible({
    timeout: 2 * 60_000,
  });
  const clip = bob.locator('video[aria-label="clip.webm"]');
  await expect(clip).toHaveCount(1);
  // Настоящий ролик из хранилища: браузер знает длину и перематывает его.
  await expect.poll(() => clip.evaluate((v: HTMLVideoElement) => v.duration)).toBeGreaterThan(2);
  const at = await clip.evaluate(
    (v: HTMLVideoElement) =>
      new Promise<number>((resolve) => {
        v.addEventListener('seeked', () => resolve(v.currentTime), { once: true });
        v.currentTime = 2;
      }),
  );
  expect(at).toBe(2);

  // Замечание к моменту — ответ без @имени, агент его получает.
  await bob.getByRole('button', { name: 'Замечание к этому моменту' }).click();
  const input = composer(bob).getByRole('textbox');
  await expect(input).toHaveValue('0:02 — ');
  await input.pressSequentially('здесь темно');
  await composer(bob).getByRole('button', { name: 'Отправить' }).click();
  await expect(
    agentReply(bob, /Готово \(e2e mock\).*в ответ на chat:m\d+\/clip\.webm.*0:02 — здесь темно/s, ADMIN_BOT).last(),
  ).toBeVisible({ timeout: 2 * 60_000 });
});

test('voice: bob chooses who transcribes, records his voice — the agent gets the text, the recording plays in the chat', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await bob.goto('/config/llms');
  await bob.getByLabel('Расшифровка голоса:').selectOption({ label: 'e2e-mock' });
  await expect(bob.getByText('Расшифровка голоса обновлена')).toBeVisible();

  await inSession(bob);
  const input = composer(bob).getByRole('textbox');
  await input.fill('Срочно.');
  const recording = composer(bob).getByRole('button', { name: 'Идёт запись' });
  // Кнопкой: держим, пока говорим.
  await composer(bob).getByRole('button', { name: 'Записать голос' }).hover();
  await bob.mouse.down();
  await expect(recording).toContainText('0:02');
  await expect(composer(bob).getByRole('button', { name: 'Отправить' })).toBeDisabled();
  await bob.mouse.up();
  // Отпустил — ушло само, с набранным раньше. Сказано «Алиса, …»: обращение уже набрано.
  await expect(messages(bob, 'Срочно. @alice, почини вход (e2e голос)').first()).toBeVisible();
  await expect(input).toHaveValue('');
  // Агент получает текст, а о записи не знает.
  const answer = agentReply(bob, /Готово \(e2e mock\).*Срочно\. alice, почини вход \(e2e голос\)/s).last();
  await expect(answer).toBeVisible({ timeout: 2 * 60_000 });
  await expect(answer).not.toContainText('voice-');
  // Клавишей — так же; пробелы от удержания в текст не попадают.
  await bob.keyboard.down('Control');
  await bob.keyboard.down('Space');
  await expect(recording).toContainText('0:02');
  await bob.keyboard.up('Control');
  await bob.keyboard.down('Space');
  await bob.keyboard.up('Space');
  await expect(messages(bob, /(?<!Срочно\. )@alice, почини вход \(e2e голос\)/).first()).toBeVisible();
  await expect(input).toHaveValue('');

  // Запись — из настоящего хранилища: браузер знает её длину.
  const voice = messages(bob, 'почини вход').first().locator('audio');
  await expect.poll(() => voice.evaluate((a: HTMLAudioElement) => a.duration)).toBeGreaterThan(1.5);
  expect(await voice.evaluate((a: HTMLAudioElement) => a.duration)).toBeLessThan(60);
  await expect(
    agentReply(bob, /Готово \(e2e mock\).*(?<!Срочно\. )alice, почини вход \(e2e голос\)/s).last(),
  ).toBeVisible({ timeout: 2 * 60_000 });
});

test('env: bob sets a variable and a secret — the admin bot hears of it, passes the secret by name and restarts the station', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await bob.goto('/config/projects/1');
  const project = bob.getByTestId('project-1');
  await project.getByRole('button', { name: /Переменные и секреты/ }).click();
  await project.getByLabel('Задать переменную: ИМЯ').fill('E2E_MODE');
  await project.getByLabel('Задать переменную: значение').fill('on');
  await project.getByRole('button', { name: 'Задать переменную' }).click();
  await project.getByLabel('Задать секрет: ИМЯ').fill('E2E_TOKEN');
  await project.getByLabel('Задать секрет: значение').fill('tok-e2e-123');
  await project.getByRole('button', { name: 'Задать секрет' }).click();
  // Переменная видна со значением; секрет — только админу (bob) и по кнопке.
  await expect(project.getByTestId('project-var-E2E_MODE')).toContainText('on');
  const secret = project.getByTestId('project-var-E2E_TOKEN');
  await expect(secret).toBeVisible();
  await expect(secret).not.toContainText('tok-e2e-123');
  await secret.getByRole('button', { name: 'Показать' }).click();
  await expect(secret).toContainText('tok-e2e-123');

  // Боту-админу — сообщения с упоминанием в чате проекта, который есть у
  // bob в списке: это сессия, он в неё писал.
  await inSession(bob);
  await expect(messages(bob, `@${ADMIN_BOT} переменные проекта «${PROJECT}» изменились`)).toBeVisible();
  await expect(messages(bob, `@${ADMIN_BOT} секреты проекта «${PROJECT}» изменились`)).toBeVisible();

  // Бот-админ передаёт значения на станцию: секрет — по имени, значение
  // модели не возвращается.
  await send(bob, `@${ADMIN_BOT} передай переменную ${WS}`);
  await expect(agentReply(bob, `Переменная E2E_MODE передана на станцию ${WS}`, ADMIN_BOT).last()).toBeVisible({
    timeout: 2 * 60_000,
  });
  await send(bob, `@${ADMIN_BOT} передай секрет ${WS}`);
  await expect(agentReply(bob, `Секрет E2E_TOKEN передан на станцию ${WS}`, ADMIN_BOT).last()).toBeVisible({
    timeout: 2 * 60_000,
  });
  await expect(agentReply(bob, 'tok-e2e-123', ADMIN_BOT)).toHaveCount(0);

  // Новые значения — после перезапуска станции ботом-админом.
  await send(bob, `@${ADMIN_BOT} перезапусти станцию ${WS}`);
  await expect(agentReply(bob, /Готово \(e2e mock\).*перезапущена/s, ADMIN_BOT).last()).toBeVisible({ timeout: 3 * 60_000 });
  await send(bob, `@${ADMIN_BOT} покажи окружение ${WS}`);
  const reply = agentReply(bob, /Готово \(e2e mock\).*mode=on token=\*\*\*/s, ADMIN_BOT).last();
  await expect(reply).toBeVisible({ timeout: 2 * 60_000 });
  await expect(bob.getByText('tok-e2e-123')).toHaveCount(0);
});

test('publish: a running app has no link until asked; the admin bot publishes it, anyone opens it; unpublished, it is gone', async ({ browser }) => {
  // Приложение на станции: на каждый запрос — страница. Запускаем мимо агента:
  // предмет проверки — публикация, а не запуск.
  const page = '<h1>Магазин e2e</h1>';
  onStation(
    WS,
    `cat > /tmp/shop.sh <<'SH'
#!/bin/sh
while read -r line && [ "\${#line}" -gt 1 ]; do :; done
printf 'HTTP/1.1 200 OK\\r\\nContent-Type: text/html; charset=utf-8\\r\\nConnection: close\\r\\n\\r\\n%s' '${page}'
SH
chmod +x /tmp/shop.sh
nohup setsid nc -lk -p 3001 -e /tmp/shop.sh >/dev/null 2>&1 </dev/null &`,
  );
  const link = process.env.E2E_BASE_URL!.replace('//dev.', '//shop-e2e.app.');
  // Человек извне: без входа в ага.
  const outsider = await (await browser.newContext({ storageState: undefined })).newPage();
  const nothing = outsider.getByText('Здесь ничего не опубликовано');
  await outsider.goto(link);
  await expect(nothing).toBeVisible();

  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} опубликуй магазин на ${WS}`);
  await expect(agentReply(bob, `Опубликовано: ${link}`, ADMIN_BOT).last()).toBeVisible({ timeout: 2 * 60_000 });
  await outsider.goto(link);
  await expect(outsider.getByRole('heading', { name: 'Магазин e2e' })).toBeVisible();

  // Проект: ссылка видна участнику, публикация — в истории.
  const alice = await as(browser, 'alice');
  await alice.goto('/config/projects/1/apps');
  const app = alice.getByTestId('project-app').filter({ hasText: 'shop-e2e' });
  await expect(app.getByRole('link')).toHaveAttribute('href', link);
  await expect(app).not.toContainText('не отвечает');
  await expect(app).not.toContainText(`${WS}:3001`);
  await expect(await openTechDetails(alice.getByTestId('project-apps'))).toContainText(`${WS}:3001`);
  await alice.goto('/config/projects/1/history');
  await expect(alice.getByTestId('project-history')).toContainText(`@${ADMIN_BOT}: опубликовал приложение shop-e2e`);
  await expect(alice.getByTestId('project-history')).not.toContainText(`${WS}:3001`);

  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} сними магазин`);
  await expect(agentReply(bob, 'Публикация снята', ADMIN_BOT).last()).toBeVisible({ timeout: 2 * 60_000 });
  await outsider.goto(link);
  await expect(nothing).toBeVisible();
  // Само приложение на станции продолжает работать.
  expect(onStation(WS, 'wget -qO- http://127.0.0.1:3001/')).toContain(page);
  onStation(WS, 'pkill -f /tmp/shop.sh');
  await outsider.context().close();
});

test('folders: the admin bot grants bob’s ordinary agent a folder; revoked, it is refused', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} выдай доступ bob к /work/project на ${WS}`);
  // Ждём финальный ответ: вывод инструмента свёрнут, а «@» mock-LLM убирает.
  await expect(agentReply(bob, `Агенту bob выдан доступ к папке /work/project станции ${WS}`, ADMIN_BOT)).toBeVisible({
    timeout: 2 * 60_000,
  });

  // alice (человек) просит агента bob (обычный) записать файл — он работает
  // от своего пользователя станции только в выданной папке.
  // Настройки инструментов у агента нет: команды и `aga` работают сразу.
  const alice = await as(browser, 'alice');
  await inSession(alice);
  await send(alice, '@bob запиши файл');
  await expect(agentReply(bob, /Готово \(e2e mock\):\s*bob-wrote\s*agent-\d+/, 'bob').last()).toBeVisible({
    timeout: 2 * 60_000,
  });
  await openChanges(bob);
  await expect(bob.getByText('bob.txt').first()).toBeVisible();

  // CLI `aga` у обычного агента работает так же без настройки: взять файл
  // проекта и положить свой.
  await inSession(bob);
  await inSession(alice);
  await send(alice, '@bob забери файл');
  await expect(agentReply(bob, /Готово \(e2e mock\):\s*e2e-file.*записано: docs\/bob\.md/s, 'bob').last()).toBeVisible({
    timeout: 2 * 60_000,
  });

  // Отзываем доступ — агент bob больше не работает на станции.
  await inSession(bob);
  await send(bob, `@${ADMIN_BOT} отзови доступ bob к /work/project на ${WS}`);
  await expect(agentReply(bob, `Доступ bob к папке /work/project станции ${WS} отозван`, ADMIN_BOT)).toBeVisible({
    timeout: 2 * 60_000,
  });
  await inSession(alice);
  await send(alice, '@bob запиши файл ещё раз');
  await expect(agentReply(bob, /попроси бота-админа.*admin/s, 'bob').last()).toBeVisible({ timeout: 2 * 60_000 });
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
  // Он выделен, а чат в списке — среди ждущих ответа.
  await expect(question.getByTestId('question')).toBeVisible();
  const waiting = chatRow(bob, 'Ждёт ответа');
  await expect(waiting).toBeVisible();

  // bob не привязан к агенту alice, но его ответ на вопрос возобновляет агента.
  await replyTo(bob, question, 'да, катим');
  await expect(agentReply(bob, /Готово \(e2e mock\).*да, катим/s)).toBeVisible({ timeout: 2 * 60_000 });
  await expect(question.getByTestId('question')).toHaveCount(0);
  // Настоящая модель (E2E_LLM_MODEL) выше могла задать в этом чате свой вопрос —
  // тогда чат ждёт ответа и дальше.
  if ((await bob.getByTestId('question').count()) === 0) await expect(waiting).toHaveCount(0);
  // Агент закончил — «работает» пропало.
  await expect(bob.getByTestId('working')).toHaveCount(0);
});

test('duty: bob puts backend-lite on duty — alice sees its name, gets an answer without calling anyone and hears it in the Talk mode', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  const alice = await as(browser, 'alice');
  await inSession(alice);
  await expect(composer(alice)).toBeVisible();
  await expect(alice.getByTestId('duty')).toHaveCount(0);

  // Дежурный отвечает на mock, как и остальные агенты.
  const bot = await openUser(bob, 'backend-lite');
  const { name: label } = fixture('mock-llm-connection.json');
  await bot.getByLabel('Подключение к LLM').selectOption({ label });
  await bot.getByRole('button', { name: 'Сохранить агента' }).click();
  await expect(bob.getByText('Агент сохранён').last()).toBeVisible();
  await bot.getByRole('button', { name: 'Сделать дежурным' }).click();
  await expect(bot.getByText('дежурный', { exact: true })).toBeVisible();

  await alice.reload();
  await expect(alice.getByTestId('duty')).toContainText('backend-lite');
  await send(alice, 'e2e: кто-нибудь здесь есть?');
  await expect(agentReply(alice, /Готово \(e2e mock\).*кто-нибудь здесь есть/s, 'backend-lite')).toBeVisible({
    timeout: 2 * 60_000,
  });

  // «Общение»: ответ звучит у alice, bob видит только текст.
  await bob.goto('/config/llms');
  await bob.getByLabel('Озвучка ответов:').selectOption({ label });
  // Голос bob выбирает на слух: проба доигрывает до конца, выбранный отмечен.
  await bob.getByLabel('Текст для пробы').fill('Проверка голоса');
  await bob.getByRole('button', { name: 'Слушать: Мок второй' }).click();
  await expect(bob.getByRole('button', { name: 'Остановить: Мок второй' })).toBeVisible();
  await expect(bob.getByRole('button', { name: 'Слушать: Мок второй' })).toBeVisible();
  await bob.getByRole('button', { name: 'Выбрать: Мок второй' }).click();
  await expect(bob.getByText('Озвучка ответов обновлена')).toBeVisible();
  await expect(bob.getByRole('button', { name: 'Выбрать: Мок второй' })).toHaveAttribute('aria-pressed', 'true');
  await inSession(bob);
  const talk = composer(alice).getByRole('button', { name: 'Общение' });
  await talk.click();
  await expect(talk).toHaveAttribute('aria-pressed', 'true');
  await send(alice, 'e2e: расскажи вслух');
  const voiced = agentReply(alice, /Готово \(e2e mock\).*расскажи вслух/s, 'backend-lite');
  await expect(voiced.getByRole('button', { name: 'Остановить' })).toBeVisible({ timeout: 2 * 60_000 });
  // Доиграла до конца сама: браузер принял настоящую запись из ядра.
  await expect(voiced.getByRole('button', { name: 'Слушать' })).toBeVisible();
  await expect(voiced.getByRole('alert')).toHaveCount(0);
  const seen = agentReply(bob, /Готово \(e2e mock\).*расскажи вслух/s, 'backend-lite');
  await expect(seen).toBeVisible();
  await expect(seen.getByTestId('message-voice')).toHaveCount(0);
  await talk.click();

  // Дальше в этом чате снова отвечают только те, кого позвали.
  await openUser(bob, 'backend-lite');
  await bot.getByRole('button', { name: 'Снять с дежурства' }).click();
  await expect(bot.getByRole('button', { name: 'Сделать дежурным' })).toBeVisible();
});

test('thread: in a thread started by alice the agent answers every message', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await inSession(alice);
  await bob.goto(chatPath);

  // alice начинает нить от сообщения bob; своё сообщение агента не будит.
  await messages(alice, 'заметка без упоминания').getByRole('button', { name: 'Нить', exact: true }).click();
  await alice.getByPlaceholder('Заголовок нити').fill('Обсуждение заметки');
  await alice.getByPlaceholder('Первое сообщение нити').fill('давай обсудим');
  await alice.getByRole('button', { name: 'Начать', exact: true }).click();

  // bob пишет в нить без упоминания — агент alice отвечает в этой же нити.
  await threadLink(bob, 'Обсуждение заметки').click();
  await bob.getByPlaceholder('Сообщение в нить…').fill('а что с тестами?');
  await bob.getByPlaceholder('Сообщение в нить…').press('Enter');
  await expect(agentReply(bob, /Готово \(e2e mock\).*а что с тестами/s)).toBeVisible({ timeout: 2 * 60_000 });
});

