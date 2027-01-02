import { expect, type Browser, type Locator, type Page } from '@playwright/test';
import { PROJECT, USERS, api, authFile, type UserName } from './stand';

/** Браузер пользователя с сохранённым входом (login.setup.ts). */
export async function as(browser: Browser, user: UserName): Promise<Page> {
  const context = await browser.newContext({ storageState: authFile(user) });
  return context.newPage();
}

/** Вход через свою страницу входа (локальная учётка: логин/пароль). */
export async function loginViaLocal(page: Page, user: UserName) {
  const { login, password } = USERS[user];
  await page.goto('/');
  await page.getByLabel('Логин').fill(login);
  await page.getByLabel('Пароль').fill(password);
  await page.getByRole('button', { name: 'Войти', exact: true }).click();
  await expect(profileLink(page)).toContainText(login);
}

export function profileLink(page: Page): Locator {
  return page.locator('a[title="Профиль"]');
}

/** Строки сообщений (data-testid="message"); фильтр по тексту. */
export function messages(page: Page, text?: string | RegExp): Locator {
  const rows = page.getByTestId('message');
  return text ? rows.filter({ hasText: text }) : rows;
}

/** Сообщения агента от имени пользователя (по умолчанию alice). Шаги агента
 *  сюда не попадают — они свёрнуты в блок (`openSteps`). */
export function agentReply(page: Page, text?: string | RegExp, author = 'alice'): Locator {
  const rows = page.locator(`[data-testid="message"][data-origin="agent"][data-author="${author}"]`);
  return text ? rows.filter({ hasText: text }) : rows;
}

/** Раскрыть последний блок шагов агента и вернуть шаг с этим текстом
 *  (команда — в заголовке шага, вывод — внутри). */
export async function openStep(page: Page, text: string, author = 'alice'): Promise<Locator> {
  const step = page.locator(`[data-testid="step"][data-author="${author}"]`).filter({ hasText: text }).last();
  await expect(step).toBeAttached({ timeout: 2 * 60_000 });
  await step.locator('xpath=..').locator('> summary').click();
  await step.locator('> summary').click();
  return step;
}

/** Раскрыть папку проекта на странице «Файлы»: дерево начинается с корня
 *  станции, проект — в `/work/project`. */
export async function openProjectFolder(page: Page) {
  await page.getByRole('button', { name: /📁 work$/ }).click();
  await page.getByRole('button', { name: /📁 project$/ }).click();
}

/** Поле ввода основного чата (у открытой нити — своё). */
export function composer(page: Page): Locator {
  return page.getByTestId('composer').filter({ has: page.getByPlaceholder('Введите сообщение...') });
}

/** Нить справа от чата. */
export function threadPanel(page: Page): Locator {
  return page.getByTestId('thread-panel');
}

/** Ссылка на нить под сообщением. */
export function threadLink(page: Page, title: string): Locator {
  return page.getByTestId('thread-link').filter({ hasText: title });
}

/** Ответить на сообщение: «Ответить» → то же поле ввода с пометкой, на что
 *  ответ → «Отправить». */
export async function replyTo(page: Page, message: Locator, body: string) {
  await message.getByRole('button', { name: 'Ответить' }).first().click();
  await expect(page.getByTestId('reply-to')).toBeVisible();
  await composer(page).getByRole('textbox').fill(body);
  await composer(page).getByRole('button', { name: 'Отправить' }).click();
  await expect(page.getByTestId('reply-to')).toHaveCount(0);
}

/** Боковая панель: в чатах — выбор проекта, чаты и «Новый чат». */
export function sidebar(page: Page): Locator {
  return page.getByTestId('sidebar');
}

/** Чаты проекта: режим чатов, проект выбран в боковой панели. */
export async function openProjectChats(page: Page, project: string) {
  const select = sidebar(page).locator('select');
  // Перезапуск контейнера (50-resilience) меняет сетевые интерфейсы хоста, и
  // браузер обрывает загрузку (ERR_NETWORK_CHANGED) — тогда открываем заново.
  await expect(async () => {
    await page.goto('/chat');
    await expect(select).toBeVisible({ timeout: 5_000 });
  }).toPass({ timeout: 30_000 });
  await select.selectOption({ label: project });
  await expect(page).toHaveURL(/[?&]project=\d+/);
}

/** Строка чата в боковой панели. */
export function chatRow(page: Page, title: string | RegExp): Locator {
  return sidebar(page).getByTestId('chat-row').filter({ hasText: title });
}

/** Группа чатов в боковой панели: «Мои», «Поделились со мной»… */
export function chatGroup(page: Page, name: string): Locator {
  return sidebar(page)
    .locator('section')
    .filter({ has: page.getByRole('heading', { name, exact: true }) });
}

/** Открыть сессию проекта site (её открывает 40-agent-cycle): это
 *  последний чат проекта, название у него — из первого сообщения. */
export async function openSessionChat(page: Page) {
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.name === PROJECT);
  const ids = (await api<any[]>('bob', 'GET', '/chats'))
    .filter((c) => c.project_id === project.id && c.state === 'OPEN')
    .map((c) => c.id);
  await page.goto(`/chat/${Math.max(...ids)}`);
  await expect(composer(page)).toBeVisible();
}

/** Чат сида для переписки людей: агентов в нём никто не зовёт. */
export const PEOPLE_CHAT = { project: 'tasks', title: 'Идеи' };

/** Открыть чат проекта из боковой панели. */
export async function openChat(page: Page, chat: { project: string; title: string }) {
  await openProjectChats(page, chat.project);
  await chatRow(page, chat.title).click();
  await expect(composer(page)).toBeVisible();
}

/** Раскрыть «Технические детали»: ветки и станции у участника свёрнуты, пока он их
 *  не развернул, — aga это помнит, поэтому раскрывать каждый блок можно один раз. */
export async function openTechDetails(within: Page | Locator): Promise<Locator> {
  const details = within.getByTestId('tech-details');
  await expect(details).not.toHaveAttribute('open', /.*/);
  await details.locator('summary').click();
  return details;
}

/** Станция на странице Spaces: выбрать в списке, вернуть её детали. Станция
 *  `ws-1` в интерфейсе называется `space-1`. */
export async function openSpace(page: Page, ws = 'ws-1'): Promise<Locator> {
  await page.goto('/spaces');
  await page.locator('[data-testid^="station-"]').filter({ hasText: ws.replace('ws-', 'space-') }).click();
  return page.locator('[data-testid^="station-details-"]');
}

/** Сообщение в основной чат (поле ввода внизу страницы). Ждём именно своё: mock
 *  повторяет вопрос в ответе и может ответить раньше, чем мы посмотрим. */
export async function send(page: Page, body: string) {
  await composer(page).getByRole('textbox').fill(body);
  await composer(page).getByRole('button', { name: 'Отправить' }).click();
  const own = page.locator('[data-testid="message"][data-origin="user"]');
  await expect(own.filter({ hasText: body })).toBeVisible();
}

/** Строка пользователя в левом списке страницы «Users». */
export function userRow(page: Page, name: string) {
  return page.getByTestId('user').filter({ hasText: new RegExp(`\\b${name}\\b`) });
}

/** Детали выбранного пользователя справа. */
export function userDetails(page: Page) {
  return page.locator('[data-testid^="user-details-"]');
}

/** Открыть пользователя на странице «Users» (агент настраивается в его деталях). */
export async function openUser(page: Page, name: string) {
  await page.goto('/config/users');
  await userRow(page, name).click();
  return userDetails(page);
}
