import { expect, test, type Page } from '@playwright/test';
import { api, workloads } from './lib/stand';
import { agentReply, as, chatRow, composer, messages, openProjectChats, openSpace, openStep, openUser, send, sidebar } from './lib/ui';

// Суперадмин кластера: bob (суперпользователь) просит его в проекте кластера, и он
// меняет настоящий кластер — своим процессом (`aga superadmin`) и под своей
// учёткой. Проверяем то, чего нет в тестах ядра: чужой браузер, права подов, git
// из оболочки кластера, станцию, которая правда поднялась, ответ голосом в «Общении» и
// настройку aga: защищённое поле и то, что заведённое видят другие.
// Нужны подключение e2e-mock и голос из 40-agent-cycle: настоящая модель сида здесь ни к чему.
test.describe.configure({ mode: 'serial' });

const BOT = 'superadmin';
/** Проект кластера: ядро заводит его само. */
const CLUSTER = 'cluster';
let chatPath = '';
let station = '';

const reply = (page: Page, text: string | RegExp) => agentReply(page, text, BOT).last();
/** Ответ на вопрос в чате с суперадмином. Не `send`: «да» есть внутри других реплик. */
async function say(page: Page, word: string) {
  await composer(page).getByRole('textbox').fill(word);
  await composer(page).getByRole('button', { name: 'Отправить' }).click();
}
/** Станция в списке страницы Spaces. */
const inList = (page: Page) =>
  page.locator('[data-testid^="station-"]').filter({ hasText: station.replace('ws-', 'space-') });

test('superadmin: bob points it at the mock LLM; alice cannot appoint one', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  const details = await openUser(bob, BOT);
  await expect(details).toContainText('суперадмин');
  await details.getByLabel('Подключение к LLM').selectOption({ label: 'e2e-mock' });
  await details.getByRole('button', { name: 'Сохранить агента' }).click();
  await expect(bob.getByText('Агент сохранён').last()).toBeVisible();

  const alice = await as(browser, 'alice');
  const seen = await openUser(alice, BOT);
  await expect(seen).toContainText('суперадмин');
  await expect(seen.getByRole('button', { name: /суперадмин/i })).toHaveCount(0);
});

test('cluster project: bob runs a command in the cluster, alice sees nothing of it', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await openProjectChats(bob, CLUSTER);
  await sidebar(bob).getByRole('button', { name: 'Новый чат' }).click();
  await expect(bob).toHaveURL(/\/chat\/\d+/);
  chatPath = new URL(bob.url()).pathname;

  await send(bob, 'покажи поды стенда');
  await expect(reply(bob, /Готово \(e2e mock\).*pod\/ws-1/s)).toBeVisible({ timeout: 2 * 60_000 });
  await openStep(bob, 'cluster$ kubectl get pods -o name', BOT);

  // Чужой браузер: ни проекта, ни чата в списке нет, по ссылке он не открывается.
  const alice = await as(browser, 'alice');
  await alice.goto('/chat');
  await expect(sidebar(alice).getByRole('button', { name: 'Новый чат' })).toBeVisible();
  await expect(sidebar(alice).locator('select option', { hasText: CLUSTER })).toHaveCount(0);
  await expect(chatRow(alice, 'покажи поды стенда')).toHaveCount(0);
  await alice.goto(chatPath);
  await expect(alice.getByText('покажи поды стенда')).toHaveCount(0);
  await expect(composer(alice)).toHaveCount(0);
});

test('Talk mode: superadmin is on duty in the cluster chat by default — bob hears its answer', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата с суперадмином из прошлого шага');
  // Голос ответов — mock, его выбрал bob в 40-agent-cycle.
  const bob = await as(browser, 'bob');
  await bob.goto(chatPath);
  await expect(bob.getByTestId('duty')).toContainText(BOT);
  const talk = composer(bob).getByRole('button', { name: 'Общение' });
  await talk.click();
  await expect(talk).toHaveAttribute('aria-pressed', 'true');
  await send(bob, 'e2e: расскажи вслух');
  const voiced = reply(bob, /Готово \(e2e mock\).*расскажи вслух/s);
  await expect(voiced.getByRole('button', { name: 'Остановить' })).toBeVisible({ timeout: 2 * 60_000 });
  // Доиграла до конца сама.
  await expect(voiced.getByRole('button', { name: 'Слушать' })).toBeVisible();
  await expect(voiced.getByRole('alert')).toHaveCount(0);
  await talk.click();
});

test('cluster repo: superadmin commits and pushes from the cluster shell', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата с суперадмином из прошлого шага');
  const bob = await as(browser, 'bob');
  await bob.goto(chatPath);
  await send(bob, 'опиши кластер в репозитории');
  await expect(reply(bob, 'Станции кластера (e2e)')).toBeVisible({ timeout: 2 * 60_000 });

  const project = (await api<{ id: number; is_cluster: boolean }[]>('bob', 'GET', '/projects')).find((p) => p.is_cluster)!;
  const git = await api<{ branches: { name: string; subject: string; author: string }[] }>('bob', 'GET', `/projects/${project.id}/git`);
  expect(git.branches).toEqual([
    expect.objectContaining({ name: 'main', subject: 'Станции кластера (e2e)', author: BOT }),
  ]);
});

test('station: created for a team on request, deleted only after «да»', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата с суперадмином из прошлого шага');
  const bob = await as(browser, 'bob');
  await bob.goto(chatPath);

  await send(bob, 'создай станцию для команды ollama');
  const created = reply(bob, /Станция ws-\d+ готова/);
  await expect(created).toBeVisible({ timeout: 6 * 60_000 });
  station = (await created.innerText()).match(/ws-\d+/)![0];
  await expect(await openSpace(bob, station)).toContainText('ollama');
  expect(workloads()).toContain(`statefulset.apps/${station}`);

  // Без согласия станция на месте.
  await bob.goto(chatPath);
  await send(bob, `удали станцию ${station}`);
  await expect(reply(bob, `Удалить станцию ${station}`)).toBeVisible({ timeout: 2 * 60_000 });
  await say(bob, 'нет');
  await expect(reply(bob, /Не выполнено/)).toBeVisible({ timeout: 2 * 60_000 });
  const ids = async () => (await api<{ id: number }[]>('bob', 'GET', '/workstations')).map((w) => `ws-${w.id}`);
  expect(await ids()).toContain(station);

  // Согласие — «да» следующим сообщением.
  await send(bob, `удали станцию ${station} всё-таки`);
  await expect(agentReply(bob, `Удалить станцию ${station}`, BOT)).toHaveCount(2, { timeout: 2 * 60_000 });
  await say(bob, 'да');
  await expect(reply(bob, `Станция ${station} удалена вместе с томом`)).toBeVisible({ timeout: 5 * 60_000 });
  await bob.goto('/spaces');
  await expect(bob.locator('[data-testid^="station-"]').first()).toBeVisible();
  await expect(inList(bob)).toHaveCount(0);
  expect(workloads()).not.toContain(station);
});

test('aga settings: bob gets a team, a project and a secret without leaving the chat', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата с суперадмином из прошлого шага');
  const bob = await as(browser, 'bob');
  await bob.goto(chatPath);
  await send(bob, 'создай команду e2e-docs с alice');
  await expect(reply(bob, 'Команда «e2e-docs» создана')).toBeVisible({ timeout: 2 * 60_000 });
  await send(bob, 'создай проект e2e-shop');
  const created = reply(bob, 'Проект «e2e-shop» создан');
  await expect(created).toBeVisible({ timeout: 2 * 60_000 });
  const projectPath = (await created.getByRole('link', { name: 'e2e-shop' }).getAttribute('href'))!;

  // Ключ — в поле под вопросом: в переписке его нет ни у кого.
  await send(bob, 'задай секрет проекта');
  const question = reply(bob, 'Нужно значение секрета E2E_KEY');
  await question.getByLabel('Ключ или пароль').fill('e2e-s3cret');
  await question.getByRole('button', { name: 'Сохранить' }).click();
  await expect(reply(bob, 'Секрет E2E_KEY проекта «e2e-shop» задан')).toBeVisible({ timeout: 2 * 60_000 });
  await expect(messages(bob, '***')).toBeVisible();
  await expect(bob.getByText('e2e-s3cret')).toHaveCount(0);
  await expect(bob.getByTestId('secret-answer')).toHaveCount(0);

  // alice — в новой команде: проект у неё есть, а в истории видно, кто что сделал.
  const alice = await as(browser, 'alice');
  await openProjectChats(alice, 'e2e-shop');
  await alice.goto(projectPath);
  await alice.getByRole('button', { name: 'История' }).click();
  const secretSet = alice.getByTestId('project-history-entry').filter({ hasText: 'E2E_KEY' });
  await expect(secretSet).toContainText(`@${BOT} по просьбе @bob: задал секрет`);

  await send(bob, 'убери секрет проекта');
  await expect(reply(bob, 'Удалить секрет E2E_KEY')).toBeVisible({ timeout: 2 * 60_000 });
  await say(bob, 'да');
  await expect(reply(bob, 'Удалено: секрет E2E_KEY')).toBeVisible({ timeout: 2 * 60_000 });
});
