import { expect, test } from '@playwright/test';
import { PROJECT, api } from './lib/stand';
import { agentReply, as, composer, send } from './lib/ui';

// Настоящая LLM делает работу на станции: агент-админ команды ollama создаёт
// файл командой shell. Бот — из сида, как есть. Включается переменной
// E2E_LLM_MODEL: `make llm-up`, затем `E2E_LLM_MODEL=granite4:tiny-h make e2e`
// (модель — у подключения `ollama-local`). Прогон агента идёт минуты, поэтому
// по умолчанию тест пропущен. От остальных файлов не зависит:
// `bash e2e/run.sh 60-real-llm`.
const FILE = 'hello-e2e.txt';

test.skip(!process.env.E2E_LLM_MODEL, 'E2E_LLM_MODEL не задан — тест с настоящей LLM пропущен');

test('real LLM: ops-lite creates a file in the station', async ({ browser }) => {
  test.setTimeout(30 * 60_000);

  // 40-agent-cycle выключает ops-lite, чтобы он не мешал mock-агентам.
  const agent = (await api<any[]>('bob', 'GET', '/agents')).find((a) => a.user_name === 'ops-lite');
  const setEnabled = (enabled: boolean) =>
    api('bob', 'PATCH', `/agents/${agent.id}`, {
      user_id: agent.user_id,
      description: agent.description,
      max_iterations: agent.max_iterations,
      llm_id: agent.llm_id,
      skills: agent.skills,
      mcp: agent.mcp,
      enabled,
    });
  await setEnabled(true);
  // Чат — новый: с перепиской прошлых сценариев запрос вдвое длиннее, и модель
  // на CPU не успевает прочесть его за время ожидания ответа LLM.
  const project = (await api<any[]>('bob', 'GET', '/projects')).find((p) => p.name === PROJECT);
  const session = await api('bob', 'POST', '/sessions', { project_id: project.id });
  const ws = (await api<any[]>('bob', 'GET', '/workstations')).find((w) => w.name === 'ws-1');

  try {
    const bob = await as(browser, 'bob');
    await bob.goto(`/chat/${session.chat_id ?? session.id}`);
    await expect(composer(bob)).toBeVisible();
    await send(bob, `@ops-lite создай на станции ws-1 файл /work/project/${FILE} со строкой привет`);

    // Агент ответил, и файл появился на станции.
    await expect(agentReply(bob, undefined, 'ops-lite').first()).toBeVisible({ timeout: 25 * 60_000 });
    await expect
      .poll(async () => (await api('bob', 'GET', `/workstations/${ws.id}/tree?path=work/project`)).entries.map((e: any) => e.name), {
        timeout: 5 * 60_000,
      })
      .toContain(FILE);
  } finally {
    await setEnabled(agent.enabled);
  }
});
