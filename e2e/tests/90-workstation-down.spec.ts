import { expect, test } from '@playwright/test';
import { api } from './lib/stand';
import { agentReply, as, card, openSessionChat, send } from './lib/ui';

// Станция упала: админ помечает ws-2 как down — UI это показывает, агент
// занять её не может. Идёт последним: после него ws-2 до следующего сида
// недоступна.

test('workstation down: marked in the UI, the agent cannot take it', async ({ browser }) => {
  // Пометить станцию упавшей в веб-клиенте нельзя — только API админа.
  const ws2 = (await api<any[]>('bob', 'GET', '/workstations')).find((w) => w.name === 'ws-2');
  await api('bob', 'POST', `/workstations/${ws2.id}/down`);

  const alice = await as(browser, 'alice');
  await alice.goto('/workstations');
  await expect(card(alice, /^ws-2\b/)).toContainText('down');

  // Агент alice (mock) пробует занять ws-2 — отказ с причиной.
  const bob = await as(browser, 'bob');
  await openSessionChat(bob);
  await send(bob, '@alice займи станцию ws-2');
  await expect(agentReply(bob, /Готово \(e2e mock\).*не готова \(состояние: down\)/s)).toBeVisible({
    timeout: 2 * 60_000,
  });
});
