import { expect, test } from '@playwright/test';
import { api } from './lib/stand';
import { agentReply, as, openSessionChat, send } from './lib/ui';

// Настоящая LLM делает работу в станции: агент-админ создаёт файл командой
// shell. Включается переменной E2E_LLM_MODEL (модель ollama, например модель
// стенда granite4:tiny-h): `E2E_LLM_MODEL=granite4:tiny-h make dev-e2e`.
// Локально прогон агента идёт минуты, поэтому по умолчанию тест пропущен.
const MODEL = process.env.E2E_LLM_MODEL;
const FILE = 'hello-e2e.txt';

test.skip(!MODEL, 'E2E_LLM_MODEL не задан — тест с настоящей LLM пропущен');

test(`real LLM (${MODEL}): the admin agent creates a file in the station`, async ({ browser }) => {
  test.setTimeout(30 * 60_000);

  // Подготовка через API: подключение к ollama с выбранной моделью и агент
  // alice на нём — с флагом агента-админа.
  const llm = await api('bob', 'POST', '/llms', {
    name: `e2e-real-${Date.now()}`,
    api_url: 'http://ollama:11434/v1',
    model_name: MODEL,
    // Как у ollama-local из сида: маленькие модели при низкой температуре
    // стабильнее работают с инструментами.
    temperature: 0.2,
  });
  // Агент alice (сид; 40-agent-cycle включил его, перевёл на mock и сделал
  // админом) — на время теста на настоящей LLM; после теста — прежние настройки.
  const agent = (await api<any[]>('bob', 'GET', '/agents')).find((a) => a.user_name === 'alice');
  const settings = (a: any) => ({
    user_id: a.user_id,
    description: a.description,
    tools: a.tools,
    max_iterations: a.max_iterations,
    llm_id: a.llm_id,
    skills: a.skills,
    mcp: a.mcp,
    enabled: a.enabled,
  });
  const previous = settings(agent);
  const wasAdmin = Boolean(agent.is_admin);
  // Агентом-админом назначает админ, настраивает агента человек только сам.
  await api('bob', 'POST', `/agents/${agent.id}/admin`, { admin: true });
  await api('alice', 'PATCH', `/agents/${agent.id}`, {
    ...previous,
    description:
      'Ты агент-админ станции ws-1: работаешь от root через инструмент shell. ' +
      'Файл создавай командой echo с перенаправлением. Отвечай кратко.',
    tools: ['ls', 'cat'],
    max_iterations: 6,
    llm_id: llm.id,
    enabled: true,
  });
  const ws = (await api<any[]>('bob', 'GET', '/workstations')).find((w) => w.name === 'ws-1');

  try {
    const bob = await as(browser, 'bob');
    await openSessionChat(bob);
    await send(bob, `@alice создай на станции ws-1 файл /work/project/${FILE} со строкой привет`);

    // Агент выполнил команду (шаг в чате) и ответил; файл появился в станции.
    await expect(agentReply(bob, FILE).first()).toBeVisible({ timeout: 25 * 60_000 });
    await expect
      .poll(async () => (await api('bob', 'GET', `/workstations/${ws.id}/tree?path=work/project`)).entries.map((e: any) => e.name), {
        timeout: 5 * 60_000,
      })
      .toContain(FILE);
  } finally {
    await api('bob', 'POST', `/agents/${agent.id}/admin`, { admin: wasAdmin });
    await api('alice', 'PATCH', `/agents/${agent.id}`, previous);
  }
});
