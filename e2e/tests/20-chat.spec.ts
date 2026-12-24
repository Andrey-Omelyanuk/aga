import { expect, test } from '@playwright/test';
import {
  PEOPLE_CHAT as CHAT,
  as,
  chatRow,
  messages,
  openChat,
  openProjectChats,
  replyTo,
  send,
  sidebar,
  threadLink,
  threadPanel,
} from './lib/ui';
import { PROJECT } from './lib/stand';

// Чат между людьми в двух браузерах — чат сида в проекте `mobile` (bob и alice
// — члены его команды; агентов здесь никто не зовёт). Всё, что пишет один,
// другой видит без перезагрузки — через websocket Centrifugo.
const run = Date.now(); // уникальные тексты: повторный прогон без сида не спутает сообщения

// Оставшаяся страница с открытым чатом отмечала бы его прочитанным.
test.afterEach(async ({ browser }) => {
  for (const context of browser.contexts()) await context.close();
});

test('message from alice reaches bob live', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openChat(alice, CHAT);
  await openChat(bob, CHAT);
  // Сообщение несёт само событие: перечитать чат браузеру bob не дают.
  await bob.route(/\/chats\/\d+$/, (route) => route.abort());

  await send(alice, `привет от alice ${run}`);
  const received = messages(bob, `привет от alice ${run}`);
  await expect(received).toBeVisible();
  await expect(received).toHaveAttribute('data-author', 'alice');
  await expect(received).toHaveAttribute('data-origin', 'user');
});

test('reply to a message reaches the other side', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openChat(alice, CHAT);
  await openChat(bob, CHAT);

  await send(alice, `вопрос alice ${run}`);
  const question = messages(bob, `вопрос alice ${run}`);
  await replyTo(bob, question, `ответ bob ${run}`);

  await expect(messages(alice, `ответ bob ${run}`)).toHaveAttribute('data-author', 'bob');
});

test('thread: alice starts it, bob writes there, bob sends a message to the parent', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openChat(alice, CHAT);
  await openChat(bob, CHAT);

  // alice начинает нить от своего сообщения: заголовок + первое сообщение.
  await send(alice, `тема для нити ${run}`);
  await messages(alice, `тема для нити ${run}`).getByRole('button', { name: 'Нить', exact: true }).click();
  await alice.getByPlaceholder('Заголовок нити').fill(`Нить ${run}`);
  await alice.getByPlaceholder('Первое сообщение нити').fill(`начало нити ${run}`);
  await alice.getByRole('button', { name: 'Начать', exact: true }).click();

  // Начатая нить сразу открыта у alice справа от чата.
  await expect(threadPanel(alice).getByRole('heading', { name: `Нить ${run}` })).toBeVisible();

  // У bob под сообщением появилась ссылка на нить; открыл — пишет в неё.
  await threadLink(bob, `Нить ${run}`).click();
  await expect(messages(bob, `начало нити ${run}`)).toBeVisible();
  await bob.getByPlaceholder('Сообщение в нить…').fill(`bob в нити ${run}`);
  await bob.getByPlaceholder('Сообщение в нить…').press('Enter');

  // alice видит сообщение bob в открытой нити.
  await expect(messages(alice, `bob в нити ${run}`)).toHaveAttribute('data-author', 'bob');

  // bob отправляет своё сообщение из нити в родительский чат — у alice копия
  // со ссылкой на исходное сообщение.
  await messages(bob, `bob в нити ${run}`).first().getByRole('button', { name: 'В основной чат' }).click();
  const copy = messages(alice, `bob в нити ${run}`).filter({ hasText: 'Из нити' });
  await expect(copy).toBeVisible();
});

test('shortcut /review adds the hidden note to the message', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openChat(alice, CHAT);
  await openChat(bob, CHAT);

  // Сокращение review — из сида: «Проверь дифф и прогони тесты…».
  await send(alice, `глянь фикс ${run} /review`);
  const msg = messages(bob, `глянь фикс ${run}`);
  await msg.getByRole('button', { name: 'Показать заметку' }).click();
  await expect(msg).toContainText('Проверь дифф и прогони тесты');
});

test('unread: a message in another chat shows in the list, opening the chat clears it', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  // Прочитать всё, что накопилось, и уйти из чата.
  await openChat(bob, CHAT);
  await expect(messages(bob).first()).toBeVisible();
  await openProjectChats(bob, CHAT.project);
  const row = chatRow(bob, CHAT.title);
  await expect(row.getByTestId('unread')).toHaveCount(0);

  await openChat(alice, CHAT);
  await alice.getByPlaceholder('Введите сообщение...').fill(`**непрочитанное** ${run}`);
  await alice.getByPlaceholder('Введите сообщение...').press('Enter');
  await expect(messages(alice, `непрочитанное ${run}`)).toBeVisible();
  await expect(row.getByTestId('unread')).toHaveText('1');
  // В строке — последняя реплика без разметки.
  await expect(row).toContainText(`alice: непрочитанное ${run}`);

  await row.click();
  await expect(messages(bob, `непрочитанное ${run}`)).toBeVisible();
  await openProjectChats(bob, CHAT.project);
  await expect(chatRow(bob, CHAT.title)).toBeVisible();
  await expect(chatRow(bob, CHAT.title).getByTestId('unread')).toHaveCount(0);
});

test('new chat: named after its first message, its owner closes it — then it is read-only', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openProjectChats(alice, PROJECT);
  await sidebar(alice).getByRole('button', { name: 'Новый чат', exact: true }).click();
  await expect(alice).toHaveURL(/\/chat\/\d+/);
  const title = `Проверить сборку ${run}`;
  await send(alice, title);
  await expect(alice.getByRole('heading', { level: 1, name: title })).toBeVisible();
  await expect(chatRow(alice, title)).toBeVisible();

  // bob в команде проекта: пишет в чат; закрывает — владелец.
  // Открыл по ссылке — в боковой панели проект этого чата и сам чат.
  await bob.goto(new URL(alice.url()).pathname);
  await expect(chatRow(bob, title)).toBeVisible();
  await send(bob, `вижу ${run}`);

  await alice.getByRole('button', { name: 'Закрыть чат' }).click();
  await alice.getByRole('dialog').getByRole('button', { name: 'Закрыть чат' }).click();
  await expect(alice.getByTestId('read-only')).toHaveText('Чат закрыт, его можно только читать');
  await expect(alice.getByTestId('composer')).toHaveCount(0);
});
