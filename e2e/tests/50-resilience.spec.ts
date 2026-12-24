import { expect, test, type Page, type WebSocket } from '@playwright/test';
import { onStation, restart, start, stop } from './lib/stand';
import { PEOPLE_CHAT, agentReply, as, messages, openChat, openSessionChat, send } from './lib/ui';

// Устойчивость: поды Centrifugo, агент-рантайма, ядра и станции падают посреди работы.
// Браузер и рантайм переподключаются сами, сообщения не теряются и не
// дублируются. Нужен агент alice на mock из 40-agent-cycle (включён, bob в команде).
test.describe.configure({ mode: 'serial' });
const run = Date.now();

// Дождаться успешного реконнекта браузера к Centrifugo. После рестарта
// ingress ещё может вести на старый под — первая попытка centrifuge может
// упасть (502). Поэтому слушаем все pub-sub-вебсокеты и
// берём тот, что реально получил кадр `connect`, игнорируя упавшие попытки.
function waitForReconnect(page: Page, timeoutMs: number): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      page.off('websocket', onWebSocket);
      reject(new Error('Centrifugo: браузер не переподключился за отведённое время'));
    }, timeoutMs);
    const onWebSocket = (ws: WebSocket) => {
      if (!ws.url().includes('pub-sub')) return;
      ws.on('framereceived', (frame) => {
        if (String(frame.payload).includes('"connect"')) {
          clearTimeout(timer);
          page.off('websocket', onWebSocket);
          resolve();
        }
      });
    };
    page.on('websocket', onWebSocket);
  });
}

test('Centrifugo restart: browsers reconnect, people keep chatting live', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  const bob = await as(browser, 'bob');
  await openChat(alice, PEOPLE_CHAT);
  await openChat(bob, PEOPLE_CHAT);

  // Ждём, пока браузер bob заново подключится к Centrifugo: событие,
  // опубликованное до этого, браузер не получит (истории у канала нет).
  // Слушатель ставим до рестарта, чтобы поймать любую попытку реконнекта.
  const reconnected = waitForReconnect(bob, 60_000);
  restart('deploy/centrifugo', 'centrifugo');
  await reconnected;

  await send(alice, `после рестарта Centrifugo ${run}`);
  await expect(messages(bob, `после рестарта Centrifugo ${run}`)).toBeVisible();
});

test('message sent while Centrifugo is down still reaches the agent', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await openSessionChat(bob);

  // Centrifugo лежит: ядро сохраняет сообщение, но событие никуда не уходит.
  stop('deploy/centrifugo', 'centrifugo');
  try {
    await send(bob, `@alice пока шина лежит ${run}`);
  } finally {
    start('deploy/centrifugo');
  }

  // Рантайм переподключается и догружает пропущенное из БД — агент отвечает
  // ровно один раз.
  const reply = agentReply(bob, new RegExp(`Готово \\(e2e mock\\).*пока шина лежит ${run}`));
  await expect(async () => {
    await bob.reload();
    await expect(reply).toBeVisible({ timeout: 5_000 });
  }).toPass({ timeout: 2 * 60_000 });
  await bob.waitForTimeout(5_000);
  await bob.reload();
  await expect(reply).toHaveCount(1);
});

test('agent runtime restart: the next mention is answered once, old ones are not repeated', async ({ browser }) => {
  const bob = await as(browser, 'bob');
  await openSessionChat(bob);
  await expect(agentReply(bob).first()).toBeVisible();
  const before = await agentReply(bob).count();

  restart('deploy/aga-agent', 'aga-agent');

  await send(bob, `@alice после рестарта агента ${run}`);
  const reply = agentReply(bob, new RegExp(`Готово \\(e2e mock\\).*после рестарта агента ${run}`));
  await expect(reply).toBeVisible({ timeout: 2 * 60_000 });
  // Старые упоминания рантайм после старта не переигрывает: новый — один ответ.
  await bob.waitForTimeout(5_000);
  await expect(agentReply(bob)).toHaveCount(before + 1);
});

test('core pod restart: chat history survives, people keep chatting', async ({ browser }) => {
  const alice = await as(browser, 'alice');
  await openChat(alice, PEOPLE_CHAT);
  await send(alice, `до рестарта ядра ${run}`);
  await expect(messages(alice, `до рестарта ядра ${run}`)).toBeVisible();

  restart('deploy/aga-core', 'aga-core');

  await expect(async () => {
    await alice.reload();
    await expect(messages(alice, `до рестарта ядра ${run}`)).toBeVisible({ timeout: 5_000 });
  }).toPass({ timeout: 60_000 });
  await send(alice, `после рестарта ядра ${run}`);
  await expect(messages(alice, `после рестарта ядра ${run}`)).toBeVisible();
});

test('station pod is recreated: files and project environment stay, docker comes back', async () => {
  onStation('ws-1', `echo ${run} > /work/project/keep.txt; echo "export KEEP='${run}'" > /etc/aga/env`);
  restart('statefulset/ws', 'aga-workstation');
  expect(onStation('ws-1', 'cat /work/project/keep.txt')).toContain(String(run));
  expect(onStation('ws-1', 'cat /etc/aga/env')).toContain(String(run));
  onStation('ws-1', 'docker info');
});

// Известный пробел (см. README): сообщение, отправленное, пока процесс
// `aga agent` остановлен, рантайм после старта не обрабатывает — отметка
// старта отсекает всё, что было до запуска.
test.fixme('message sent while the agent process is down is answered after start', async () => {});
