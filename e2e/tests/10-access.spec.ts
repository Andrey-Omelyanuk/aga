import { expect, test } from '@playwright/test';
import { as, card, loginViaKeycloak, profileLink } from './lib/ui';

// Доступ и сессия входа в браузере: роль из Keycloak ограничивает действия,
// просроченный токен обновляется молча, выход возвращает на экран входа.

test('participant (alice) cannot free a station — only the admin (bob) gets the button', async ({ browser }) => {
  // Сид: ws-1 занята агентом alice. Освобождает занятую станцию только админ.
  const alice = await as(browser, 'alice');
  await alice.goto('/workstations');
  await expect(card(alice, /^ws-1\b/)).toContainText('Держатель @alice');
  await expect(card(alice, /^ws-1\b/).getByRole('button', { name: 'Освободить' })).toHaveCount(0);

  const bob = await as(browser, 'bob');
  await bob.goto('/workstations');
  await expect(card(bob, /^ws-1\b/).getByRole('button', { name: 'Освободить' })).toBeVisible();
});

test('expired access token is refreshed silently — no login screen', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await alice.goto('/projects');
  await expect(profileLink(alice)).toContainText('alice');

  // Токен доступа «протух»: ядро ответит 401, SPA обновит его по refresh-токену.
  await alice.evaluate(() => localStorage.setItem('aga_token', 'expired.token.value'));
  await alice.reload();
  await expect(profileLink(alice)).toContainText('alice');
  await expect(alice.getByRole('button', { name: 'Войти через SSO' })).toHaveCount(0);
  expect(await alice.evaluate(() => localStorage.getItem('aga_token'))).not.toBe('expired.token.value');
});

test('logout ends the SSO session: back to the login screen, next login asks for the password', async ({ browser }) => {
  // Отдельный вход: выход завершает SSO-сессию Keycloak, общие сессии
  // остальных тестов трогать нельзя.
  const page = await (await browser.newContext()).newPage();
  await loginViaKeycloak(page, 'alice');

  await profileLink(page).click();
  await page.getByRole('button', { name: 'Выйти' }).click();
  // Keycloak просит подтвердить выход (ядро не передаёт id_token_hint) —
  // подтверждаем, как человек, и возвращаемся в SPA.
  await expect(page).toHaveURL(/auth\.localhost/);
  await page.locator('#kc-logout').click();
  await expect(page.getByRole('button', { name: 'Войти через SSO' })).toBeVisible();
  await expect(profileLink(page)).toHaveCount(0);

  // SSO-сессии больше нет: вход снова показывает форму с паролем.
  await page.getByRole('button', { name: 'Войти через SSO' }).click();
  await expect(page.locator('#password')).toBeVisible();
});
