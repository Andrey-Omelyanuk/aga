import { expect, test, type Page } from '@playwright/test';
import { PROJECT, api } from './lib/stand';
import { as, composer, messages, send } from './lib/ui';

// Планы: агент заводит и ведёт план по просьбе в чате, а страница узнаёт об этом
// событием — через Centrifugo из другого процесса. От остальных файлов не зависит:
// бота на mock-LLM переводит сам. `bash e2e/run.sh 42-plans`.
const BOT = 'frontend-lite';
const PLAN = 'Вход без пароля (e2e)';

const plan = (page: Page) => page.getByTestId('plan').filter({ hasText: PLAN });

test('plans: a bot keeps the plan, alice cancels it', async ({ browser }) => {
  const agent = (await api<any[]>('bob', 'GET', '/agents')).find((a) => a.user_name === BOT);
  const setLlm = (llm_id: number) =>
    api('bob', 'PATCH', `/agents/${agent.id}`, {
      user_id: agent.user_id,
      description: agent.description,
      max_iterations: agent.max_iterations,
      skills: agent.skills,
      mcp: agent.mcp,
      enabled: agent.enabled,
      llm_id,
    });
  const name = 'e2e-plans';
  await api('bob', 'POST', '/llms', { name, api_url: 'http://llm-mock:8000/v1', model_name: 'mock', native_tools: true });
  const mock = (await api<any[]>('bob', 'GET', '/llms')).find((l) => l.name === name);
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.name === PROJECT);
  const session = await api('alice', 'POST', '/sessions', { project_id: project.id });
  await setLlm(mock.id);

  try {
    const alice = await as(browser, 'alice');
    const bob = await as(browser, 'bob');
    for (const page of [alice, bob]) {
      await page.goto(`/chat/${session.id}`);
      await expect(composer(page)).toBeVisible();
      await expect(page.getByTestId('plans-panel')).toContainText('Планов в этом чате пока нет');
    }

    // Попросила alice, завёл бот — без перезагрузки видят оба.
    await send(alice, `@${BOT} заведи план`);
    for (const page of [alice, bob]) {
      await expect(plan(page)).toContainText('сделано 0 из 2', { timeout: 60_000 });
      await expect(plan(page).getByTestId('plan-item').first()).toContainText('alice');
    }
    // Номера плана и пункта бот берёт из заметки: в переписке их нет.
    await send(bob, `@${BOT} отметь пункт`);
    for (const page of [alice, bob]) {
      await expect(plan(page)).toContainText('сделано 1 из 2', { timeout: 60_000 });
    }

    // Со страницы всех планов ссылка у пункта ведёт на просьбу в чате.
    await bob.goto('/plans');
    await expect(plan(bob)).toContainText(PROJECT);
    await plan(bob).getByRole('link', { name: 'в чате' }).first().click();
    await expect(bob).toHaveURL(new RegExp(`/chat/${session.id}`));
    await expect(messages(bob, 'заведи план').first()).toBeInViewport();

    // Отменяет человек — кнопкой и с подтверждением; bob видит это сразу.
    await plan(alice).getByRole('button', { name: 'Отменить план' }).click();
    await alice.getByRole('dialog').getByRole('button', { name: 'Отменить план' }).click();
    const closed = bob.getByTestId('closed-plans');
    await expect(closed).toContainText('1 закрытый план');
    await expect(plan(bob)).toBeHidden();
    await closed.locator('> summary').click();
    await expect(plan(bob)).toContainText('отменил alice');

    // История: кто попросил, какой агент сделал.
    await plan(bob).getByRole('button', { name: 'История' }).click();
    const history = bob.getByTestId('plan-history-entry');
    await expect(history.first()).toContainText('@alice: отменил план');
    await expect(history.nth(1)).toContainText(`@${BOT}: сделал пункт Письмо со ссылкой`);
    await expect(history.nth(1)).toContainText('по просьбе bob');
    await expect(history.last()).toContainText(`@${BOT}: создал план ${PLAN}`);
  } finally {
    await setLlm(agent.llm_id);
    await api('bob', 'DELETE', `/llms/${mock.id}`);
    // 45 и 50 открывают последний открытый чат проекта — это не должен быть этот.
    await api('alice', 'POST', `/chats/${session.id}/archive`, {});
  }
});
