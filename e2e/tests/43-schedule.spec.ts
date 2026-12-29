import { expect, test, type Page } from '@playwright/test';
import { PROJECT, api, withMockBot } from './lib/stand';
import { agentReply, as, composer, send, threadPanel } from './lib/ui';

// Задачи по расписанию: ставит и запускает их процесс агента по своим часам, а
// страница узнаёт об этом событиями. От остальных файлов не зависит:
// `bash e2e/run.sh 43-schedule`.
const BOT = 'frontend-lite';
const TASK = 'Проверка сайта (e2e)';

const task = (page: Page) => page.getByTestId('scheduled-task').filter({ hasText: TASK });

test('schedule: a bot runs the task on time and reports to the chat, alice cancels it', async ({ browser }) => {
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.name === PROJECT);
  const session = await api('alice', 'POST', '/sessions', { project_id: project.id });

  try {
    await withMockBot(BOT, async () => {
      const alice = await as(browser, 'alice');
      const bob = await as(browser, 'bob');
      for (const page of [alice, bob]) {
        await page.goto(`/chat/${session.id}`);
        await expect(composer(page)).toBeVisible();
        await expect(page.getByTestId('tasks-count')).toHaveCount(0);
      }

      // Попросила alice, поставил бот — без перезагрузки видят оба.
      await send(alice, `@${BOT} поставь задачу`);
      for (const page of [alice, bob]) {
        await expect(task(page)).toContainText('каждую минуту', { timeout: 60_000 });
        await expect(task(page)).toContainText(`по просьбе alice, выполняет ${BOT}`);
        await expect(page.getByTestId('tasks-count')).toHaveText('1');
      }

      // Через минуту бот сработал сам: отчёт — в чате, работа — в нити задачи.
      const report = agentReply(bob, 'проверь сайт (e2e)', BOT).first();
      await expect(report).toBeVisible({ timeout: 2 * 60_000 });
      await report.getByRole('button', { name: `Из нити: ${TASK}` }).click();
      const run = threadPanel(bob).locator('[data-testid="message"][data-author="alice"]').filter({ hasText: 'проверь сайт (e2e)' });
      await expect(run.first().getByTestId('scheduled')).toBeVisible();

      // Отменяет человек — кнопкой и с подтверждением; bob видит это сразу.
      await task(alice).getByRole('button', { name: 'Отменить задачу' }).click();
      await alice.getByRole('dialog').getByRole('button', { name: 'Отменить задачу' }).click();
      for (const page of [alice, bob]) await expect(page.getByTestId('tasks-count')).toHaveCount(0);
    });
  } finally {
    // 45 и 50 открывают последний открытый чат проекта — это не должен быть этот.
    await api('alice', 'POST', `/chats/${session.id}/archive`, {});
  }
});
