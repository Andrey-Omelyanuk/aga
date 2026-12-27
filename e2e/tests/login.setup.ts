import { expect, test as setup } from '@playwright/test';
import { USERS, api, authFile, type UserName } from './lib/stand';
import { loginViaLocal, profileLink, sidebar } from './lib/ui';

// Вход через свою страницу входа: аноним видит только экран входа, логин и
// пароль локальной учётки входят в SPA. Сессии alice и bob сохраняются —
// остальные тесты стартуют уже вошедшими.

setup('anonymous sees only the login screen', async ({ page }) => {
  await page.goto('/projects');
  await expect(page.getByRole('button', { name: 'Войти', exact: true })).toBeVisible();
  await expect(page.getByLabel('Логин')).toBeVisible();
  await expect(page.getByLabel('Пароль')).toBeVisible();
  await expect(page.getByRole('navigation')).toHaveCount(0);
});

for (const user of Object.keys(USERS) as UserName[]) {
  setup(`${user} logs in through the local login form`, async ({ page }) => {
    await loginViaLocal(page, user);
    // После входа — чаты с выбранным проектом, а не страница проектов.
    await expect(page).toHaveURL(/\/chat\?project=\d+/);
    await expect(sidebar(page).locator('select')).toHaveValue(/\d+/);
    // Роль из БД: admin — только у bob.
    if (user === 'bob') await expect(profileLink(page)).toContainText('admin');
    else await expect(profileLink(page)).not.toContainText('admin');
    await page.context().storageState({ path: authFile(user) });
  });
}

// Дежурный сида отвечает на любую переписку людей в чатах tasks, а он на платной
// LLM: e2e в неё не ходит.
setup('nobody from the seed is on duty', async () => {
  const agents = await api<any[]>('bob', 'GET', '/agents');
  for (const agent of agents.filter((a) => a.is_duty)) {
    await api('bob', 'POST', `/agents/${agent.id}/duty`, { duty: false });
  }
});
