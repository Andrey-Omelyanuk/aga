import { execFileSync } from 'node:child_process';

// Доступ к стенду мимо браузера — только для подготовки, которая не является
// предметом проверки (агент на настоящей LLM, упавшая станция). Всё, что
// проверяется, делается через UI.

export const CORE = process.env.E2E_CORE ?? 'http://api.localhost';

/** Локальные учётки стенда, совпадают с сидом (`aga seed`). Учётки
 *  ботов — без пароля, войти под ними нельзя. */
export const USERS = {
  alice: { login: 'alice', password: 'alice-pass' }, // participant
  bob: { login: 'bob', password: 'bob-pass' }, // admin
} as const;
export type UserName = keyof typeof USERS;

/** Проект сида, который ведёт команда ollama (bob, alice и боты `*-lite`): его
 *  git-репозиторий хранит ядро (`/git/1.git`, страница в первом коммите). */
export const PROJECT = 'site';

export const authFile = (user: UserName) => `.auth/${process.env.E2E_NAMESPACE}/${user}.json`;

async function token(user: UserName): Promise<string> {
  const { login, password } = USERS[user];
  const res = await fetch(`${CORE}/auth/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: login, password }),
  });
  if (!res.ok) throw new Error(`login for ${user}: ${res.status}`);
  return (await res.json()).access_token;
}

export async function api<T = any>(user: UserName, method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`${CORE}${path}`, {
    method,
    headers: {
      authorization: `Bearer ${await token(user)}`,
      ...(body === undefined ? {} : { 'content-type': 'application/json' }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${await res.text()}`);
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

/** Сделать `work`, пока бот сида отвечает на mock-LLM; потом вернуть ему его LLM. */
export async function withMockBot(bot: string, work: () => Promise<void>): Promise<void> {
  const agent = (await api<any[]>('bob', 'GET', '/agents')).find((a) => a.user_name === bot);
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
  const name = `e2e-${bot}`;
  await api('bob', 'POST', '/llms', { name, api_url: 'http://llm-mock:8000/v1', model_name: 'mock', native_tools: true });
  const mock = (await api<any[]>('bob', 'GET', '/llms')).find((l) => l.name === name);
  try {
    await setLlm(mock.id);
    await work();
  } finally {
    await setLlm(agent.llm_id);
    await api('bob', 'DELETE', `/llms/${mock.id}`);
  }
}

/** kubectl в namespace стенда (бинарь и kubeconfig даёт run.sh): тесты
 *  устойчивости роняют и поднимают его поды. */
function kubectl(...args: string[]): string {
  return execFileSync('kubectl', ['-n', process.env.E2E_NAMESPACE!, ...args], { encoding: 'utf8' });
}

const waitReady = (workload: string) => kubectl('rollout', 'status', workload, '--timeout=120s');

/** Под упал и поднялся заново; возвращается, когда новый готов. */
export function restart(workload: string, app: string): void {
  kubectl('delete', 'pod', '-l', `app=${app}`, '--wait=true');
  waitReady(workload);
}

export function stop(workload: string, app: string): void {
  kubectl('scale', '--replicas=0', workload);
  kubectl('wait', '--for=delete', 'pod', '-l', `app=${app}`, '--timeout=60s');
}

export function start(workload: string): void {
  kubectl('scale', '--replicas=1', workload);
  waitReady(workload);
}

/** Команда на станции от root — подготовка и проверка мимо агентов. */
export const onStation = (station: string, command: string) =>
  kubectl('exec', station, '--', 'sh', '-c', command);

/** Наборы и тома стенда — мимо aga: что на самом деле есть в кластере. */
export const workloads = () => kubectl('get', 'statefulset,pvc', '-o', 'name');
