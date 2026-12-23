import { expect, test } from '@playwright/test';
import { as, loginViaLocal, openSpace, profileLink } from './lib/ui';

// Доступ и сессия входа в браузере: роль из БД ограничивает действия,
// просроченный токен обновляется молча, выход возвращает на экран входа.

test('stations are read-only: neither participant nor admin gets station controls', async ({ browser }) => {
  // Сид: ws-1 с описанием. Станциями управляют только агенты-админы
  // инструментами; человек-админ тоже не управляет станциями из интерфейса.
  const alice = await as(browser, 'alice');
  const ws1 = await openSpace(alice);
  await expect(ws1).toContainText('backend');
  await expect(ws1.getByRole('button')).toHaveCount(0);

  const bob = await as(browser, 'bob');
  const bobWs1 = await openSpace(bob);
  await expect(bobWs1).toContainText('backend');
  await expect(bobWs1.getByRole('button')).toHaveCount(0);
});

test('expired access token is refreshed silently — no login screen', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await alice.goto('/projects');
  await expect(profileLink(alice)).toContainText('alice');

  // Токен доступа «протух»: ядро ответит 401, SPA обновит его по refresh-токену.
  await alice.evaluate(() => localStorage.setItem('aga_token', 'expired.token.value'));
  await alice.reload();
  await expect(profileLink(alice)).toContainText('alice');
  await expect(alice.getByRole('button', { name: 'Войти', exact: true })).toHaveCount(0);
  expect(await alice.evaluate(() => localStorage.getItem('aga_token'))).not.toBe('expired.token.value');
});

test('logout returns to the login screen, next login asks for the password', async ({ browser }) => {
  // Отдельный вход: общие сессии остальных тестов трогать нельзя.
  const page = await (await browser.newContext()).newPage();
  await loginViaLocal(page, 'alice');

  await profileLink(page).click();
  await page.getByRole('button', { name: 'Выйти' }).click();
  await expect(page.getByRole('button', { name: 'Войти', exact: true })).toBeVisible();
  await expect(page.getByLabel('Пароль')).toBeVisible();
  await expect(profileLink(page)).toHaveCount(0);
});
