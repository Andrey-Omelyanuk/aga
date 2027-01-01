import { expect, test, type Page } from '@playwright/test';
import { ADMIN_BOT } from './lib/stand';
import { agentReply, as, chatRow, composer, messages, openProjectChats, openSpace, send, sidebar } from './lib/ui';

// Чат настроек: bob (суперпользователь) просит бота-админа настроить саму aga.
// Проверяем то, чего нет в тестах ядра: чужой браузер, ответ голосом в «Общении»,
// станцию, которую подняла команда стенда, защищённое поле и то, что заведённое видят
// другие. Нужны бот-админ на e2e-mock и голос из 40-agent-cycle.
test.describe.configure({ mode: 'serial' });

/** Проект настроек: ядро заводит его само. */
const SETTINGS = 'settings';
/** Станция, поднятая командой стенда рядом с тремя его собственными (run.sh). */
const STATION = process.env.E2E_STATION!;
let chatPath = '';

const reply = (page: Page, text: string | RegExp) => agentReply(page, text, ADMIN_BOT).last();
/** Ответ на вопрос бота-админа. Не `send`: «да» есть внутри других реплик. */
async function say(page: Page, word: string) {
  await composer(page).getByRole('textbox').fill(word);
  await composer(page).getByRole('button', { name: 'Отправить' }).click();
}
/** Новый чат проекта; возвращает его адрес. */
async function newChat(page: Page, project: string): Promise<string> {
  await openProjectChats(page, project);
  await sidebar(page).getByRole('button', { name: 'Новый чат' }).click();
  await expect(page).toHaveURL(/\/chat\/\d+/);
  return new URL(page.url()).pathname;
}

test('settings project: the admin bot answers bob without a mention, alice sees nothing of it', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  chatPath = await newChat(bob, SETTINGS);
  await expect(bob.getByTestId('duty')).toContainText(ADMIN_BOT);
  await send(bob, 'e2e: что ты умеешь?');
  await expect(reply(bob, /Готово \(e2e mock\).*что ты умеешь/s)).toBeVisible({ timeout: 2 * 60_000 });

  // Чужой браузер: ни проекта, ни чата в списке нет, по ссылке он не открывается.
  const alice = await as(browser, 'alice');
  await alice.goto('/chat');
  await expect(sidebar(alice).getByRole('button', { name: 'Новый чат' })).toBeVisible();
  await expect(sidebar(alice).locator('select option', { hasText: SETTINGS })).toHaveCount(0);
  await expect(chatRow(alice, 'что ты умеешь')).toHaveCount(0);
  await alice.goto(chatPath);
  await expect(alice.getByText('что ты умеешь')).toHaveCount(0);
  await expect(composer(alice)).toHaveCount(0);
});

test('Talk mode: bob hears the answer of the admin bot in the settings chat', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата настроек из первого шага');
  // Голос ответов — mock, его выбрал bob в 40-agent-cycle.
  const bob = await as(browser, 'bob');
  await bob.goto(chatPath);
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

test('station: raised by a stand command, it shows up as nobody’s; the admin bot gives it to a team', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата настроек из первого шага');
  const bob = await as(browser, 'bob');
  // Ядро спрашивает о станциях раз в 15 секунд, страница — только при открытии.
  await expect(async () => {
    await expect(await openSpace(bob, STATION)).toContainText('без команды', { timeout: 2_000 });
  }).toPass({ timeout: 60_000 });

  await bob.goto(chatPath);
  await send(bob, `выдели станцию ${STATION}`);
  await expect(reply(bob, /Готово \(e2e mock\).*ollama/s)).toBeVisible({ timeout: 3 * 60_000 });
  await expect(await openSpace(bob, STATION)).toContainText('ollama');
});

test('aga settings: bob gets a team, a project and a secret without leaving the chat', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата настроек из первого шага');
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
  await expect(secretSet).toContainText(`@${ADMIN_BOT} по просьбе @bob: задал секрет`);

  await send(bob, 'убери секрет проекта');
  await expect(reply(bob, 'Удалить секрет E2E_KEY')).toBeVisible({ timeout: 2 * 60_000 });
  await say(bob, 'да');
  await expect(reply(bob, 'Удалено: секрет E2E_KEY')).toBeVisible({ timeout: 2 * 60_000 });
});

test('project chat: the admin bot refuses alice a secret; bob enters it, alice has no field', async ({ browser }) => {
  test.skip(!chatPath, 'нет чата настроек из первого шага');
  const alice = await as(browser, 'alice');
  const shopPath = await newChat(alice, 'e2e-shop');
  await send(alice, `@${ADMIN_BOT} задай секрет`);
  await expect(reply(alice, 'секрет задаёт только админ')).toBeVisible({ timeout: 2 * 60_000 });

  const bob = await as(browser, 'bob');
  await bob.goto(shopPath);
  await send(bob, `@${ADMIN_BOT} всё-таки задай секрет`);
  const question = 'Нужно значение секрета E2E_KEY';
  await expect(reply(alice, question)).toContainText('Ответить может только админ', { timeout: 2 * 60_000 });
  await expect(alice.getByTestId('secret-answer')).toHaveCount(0);
  await reply(bob, question).getByLabel('Ключ или пароль').fill('e2e-s3cret');
  await reply(bob, question).getByRole('button', { name: 'Сохранить' }).click();
  await expect(reply(alice, 'Секрет E2E_KEY проекта «e2e-shop» задан')).toBeVisible({ timeout: 2 * 60_000 });
  await expect(alice.getByText('e2e-s3cret')).toHaveCount(0);
});
