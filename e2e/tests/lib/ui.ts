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

/** Ближайший предок, содержащий кнопку с этим текстом, — форма/строка. */
export function closestWith(anchor: Locator, button: string): Locator {
  return anchor.locator(`xpath=ancestor::*[.//button[normalize-space()="${button}"]][1]`);
}

/** Строки сообщений (data-testid="message"); фильтр по тексту. */
export function messages(page: Page, text?: string | RegExp): Locator {
  const rows = page.getByTestId('message');
  return text ? rows.filter({ hasText: text }) : rows;
}

/** Сообщения агента от имени пользователя (по умолчанию alice). Сюда же
 *  попадают шаги агента — команды shell с выводом в «▸ скрытое». */
export function agentReply(page: Page, text?: string | RegExp, author: UserName = 'alice'): Locator {
  const rows = page.locator(`[data-testid="message"][data-origin="agent"][data-author="${author}"]`);
  return text ? rows.filter({ hasText: text }) : rows;
}

/** Ответить на сообщение: «↩ ответить» → форма ответа → «Отправить». */
export async function replyTo(page: Page, message: Locator, body: string) {
  await message.getByRole('button', { name: '↩ ответить' }).click();
  const form = closestWith(page.getByPlaceholder('Ответ…'), 'Отправить');
  await form.getByPlaceholder('Ответ…').fill(body);
  await form.getByRole('button', { name: 'Отправить' }).click();
}

/** Боковая панель: в чатах — выбор проекта, его чаты и «+ Новый чат». */
export function sidebar(page: Page): Locator {
  return page.getByTestId('sidebar');
}

/** Чаты проекта: режим чатов, проект выбран в боковой панели. */
export async function openProjectChats(page: Page, project: string) {
  await page.goto('/chat');
  await sidebar(page).locator('select').selectOption({ label: project });
  await expect(page).toHaveURL(/[?&]project=\d+/);
}

/** Открыть сессию проекта mobx-model-ui (её открывает 40-agent-cycle). */
export async function openSessionChat(page: Page) {
  await openProjectChats(page, PROJECT);
  await sidebar(page).getByRole('button', { name: /^Сессия #\d+/ }).click();
  await expect(page).toHaveURL(/\/chat\/\d+/);
}

/** Открыть чат без проекта по адресу: в боковой панели чаты всегда
 *  отобраны по проекту, и «Общего чата» там нет. */
export async function openChat(page: Page, title: string) {
  const chat = (await api<any[]>('bob', 'GET', '/chats')).find((c) => c.title === title);
  await page.goto(`/chat/${chat.id}`);
  await expect(page.getByPlaceholder('Введите сообщение...')).toBeVisible();
}

/** Станция на странице Spaces: выбрать в списке, вернуть её детали. Станция
 *  `ws-1` в интерфейсе называется `space-1`. */
export async function openSpace(page: Page, ws = 'ws-1'): Promise<Locator> {
  await page.goto('/spaces');
  await page.locator('[data-testid^="station-"]').filter({ hasText: ws.replace('ws-', 'space-') }).click();
  return page.locator('[data-testid^="station-details-"]');
}

/** Сообщение в основной чат (поле ввода внизу страницы). */
export async function send(page: Page, body: string) {
  await page.getByPlaceholder('Введите сообщение...').fill(body);
  await page.getByRole('button', { name: 'Отправить', exact: true }).last().click();
  await expect(messages(page, body)).toBeVisible();
}
