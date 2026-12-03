import { expect, test } from '@playwright/test';
import { PROJECT_GIT_URL, api } from './lib/stand';
import { agentReply, as, openSessionChat, send } from './lib/ui';

// Настоящая LLM делает работу в станции: создаёт файл командой shell.
// Включается переменной E2E_LLM_MODEL (модель ollama, например модель стенда
// granite4:tiny-h): `E2E_LLM_MODEL=granite4:tiny-h make dev-e2e`. Локально
// прогон агента идёт минуты, поэтому по умолчанию тест пропущен.
const MODEL = process.env.E2E_LLM_MODEL;
const FILE = 'hello-e2e.txt';

test.skip(!MODEL, 'E2E_LLM_MODEL не задан — тест с настоящей LLM пропущен');

test(`real LLM (${MODEL}): the agent creates a file in the station`, async ({ browser }) => {
  test.setTimeout(30 * 60_000);

  // Подготовка через API: подключение к ollama с выбранной моделью и агент alice на нём.
  const llm = await api('bob', 'POST', '/llms', {
    name: `e2e-real-${Date.now()}`,
    api_url: 'http://ollama:11434/v1',
    model_name: MODEL,
    // Как у ollama-local из сида: маленькие модели при низкой температуре
    // стабильнее работают с инструментами.
    temperature: 0.2,
  });
  const alice = await api('alice', 'GET', '/users/me');
  const set = await api('bob', 'POST', '/agent-sets', {
    name: `e2e-real-${Date.now()}`,
    agents: [
      {
        name: 'worker',
        description:
          'Ты агент в git-проекте. Сначала займи станцию инструментом take_station, ' +
          'потом выполняй просьбы командами через инструмент shell на этой станции. ' +
          'Файл создавай командой echo с перенаправлением. Отвечай кратко.',
        tools: ['ls', 'cat'],
        max_iterations: 6,
        llm_id: llm.id,
        parent: null,
        skills: [],
        listen_user_id: alice.id,
      },
    ],
  });
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.git_url === PROJECT_GIT_URL);
  // После теста — как было: прежний набор проекта (e2e-team на mock из
  // 40-agent-cycle) и свободная ws-2; на них работает 90-workstation-down.
  const ws = (await api<any[]>('bob', 'GET', '/workstations')).find((w) => w.name === 'ws-2');
  const previous = await api<any>('bob', 'GET', `/projects/${project.id}/agent-set`).catch(() => null);
  await api('bob', 'POST', `/projects/${project.id}/agent-set`, { agent_set_id: set.id });

  try {
    const bob = await as(browser, 'bob');
    await openSessionChat(bob);
    // ws-1 после 40-agent-cycle у bob — агент берёт свободную ws-2.
    await send(bob, `@alice займи станцию ws-2 и создай на ней файл /work/project/${FILE} со строкой привет`);

    // Агент выполнил команду (шаг в чате) и ответил; файл появился в станции.
    await expect(agentReply(bob, FILE).first()).toBeVisible({ timeout: 25 * 60_000 });
    await expect
      .poll(async () => (await api('bob', 'GET', `/workstations/${ws.id}/tree`)).entries.map((e: any) => e.name), {
        timeout: 5 * 60_000,
      })
      .toContain(FILE);
  } finally {
    await api('bob', 'POST', `/workstations/${ws.id}/release`);
    if (previous) {
      await api('bob', 'POST', `/projects/${project.id}/agent-set`, { agent_set_id: previous.id });
    }
  }
});
