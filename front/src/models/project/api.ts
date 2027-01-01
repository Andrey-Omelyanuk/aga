import http from '@/services/http';
import type { AgentPayload } from './Agent';
import type { TeamHistoryEntry } from './Team';
import type { User } from '@/models/core';
import type { CapabilityHistoryEntry } from './Capability';

/** Операции API конфигурации платформы (LLM, MCP, команды, агенты, каталог
 *  способностей), которых нет в CRUD `@api`-моделей: компоненты ходят сюда, а
 *  не в `http` напрямую. */

/** Тело создания/правки подключения к LLM. `api_key`: нет поля — ключ не
 *  меняется, `''` — удалить (см. `keyPatch`). */
export interface LlmPayload {
  name: string;
  api_url: string;
  api_key?: string | null;
  model_name: string;
  native_tools: boolean;
  max_tokens?: number | null;
  temperature?: number | null;
}

/** Голос для озвучки ответов. */
export interface NarratorVoice {
  id: string;
  name: string;
  /** Чей он: голоса одного движка звучат похоже. */
  group: string | null;
  noncommercial: boolean;
}

export interface NarratorVoices {
  voices: NarratorVoice[];
  /** Голос, который озвучивает ответы сейчас, если он этого сервиса. */
  chosen: string | null;
}

export const llmApi = {
  create: (payload: LlmPayload) => http.post('/llms', payload),
  update: (id: number, payload: LlmPayload) => http.patch(`/llms/${id}`, payload),
  remove: (id: number) => http.delete(`/llms/${id}`),
  /** Дефолтная LLM: id подключения или null — снять выбор. */
  setDefault: (llmId: number | null) => http.post('/settings/llm-default', { llm_id: llmId }),
  /** Подключение, которое расшифровывает голос: id или null — снять выбор. */
  setSpeech: (llmId: number | null) => http.post('/settings/llm-speech', { llm_id: llmId }),
  /** Голос, которым озвучиваются ответы: подключения или, без него, локальный. */
  setNarrator: (llmId: number | null, voice: string) =>
    http.post('/settings/llm-narrator', { llm_id: llmId, voice }),
  /** Какие голоса есть у подключения; null — локальные. */
  narratorVoices: async (llmId: number | null) =>
    (await http.get<NarratorVoices>('/settings/narrator-voices', { params: { llm_id: llmId ?? undefined } })).data,
  /** Текст пробы, прочитанный этим голосом. */
  previewVoice: async (llmId: number | null, voice: string, text: string) =>
    (
      await http.post<Blob>(
        '/settings/narrator-preview',
        { llm_id: llmId, voice, text },
        { responseType: 'blob' },
      )
    ).data,
};

export interface McpPayload {
  name: string;
  transport: 'http' | 'stdio';
  url: string;
  command: string;
  api_key?: string | null;
}

export interface McpToolInfo {
  name: string;
  description: string;
}

export const mcpApi = {
  create: (payload: McpPayload) => http.post('/mcp-servers', payload),
  update: (id: number, payload: McpPayload) => http.patch(`/mcp-servers/${id}`, payload),
  remove: (id: number) => http.delete(`/mcp-servers/${id}`),
  /** Проверка http-сервера: подключение и список его инструментов. */
  tools: async (id: number) => (await http.get<McpToolInfo[]>(`/mcp-servers/${id}/tools`)).data,
};

export const teamApi = {
  /** Только глобальный админ; он становится членом команды. */
  create: (name: string) => http.post('/teams', { name }),
  /** Переименовать команду: только глобальный админ. */
  rename: (id: number, name: string) => http.patch(`/teams/${id}`, { name }),
  addMember: (teamId: number, userId: number) =>
    http.post(`/teams/${teamId}/members`, { user_id: userId }),
  removeMember: (teamId: number, userId: number) =>
    http.delete(`/teams/${teamId}/members/${userId}`),
  /** История состава: кто, когда и кого добавил или убрал. */
  history: async (teamId: number) =>
    (await http.get<TeamHistoryEntry[]>(`/teams/${teamId}/history`)).data,
};

export const agentApi = {
  /** Привязать агента: пользователь — к себе, админ — к боту. */
  create: (payload: AgentPayload) => http.post('/agents', payload),
  /** Настройки заменяются целиком (PATCH); пользователь агента не меняется. */
  update: (id: number, payload: AgentPayload) => http.patch(`/agents/${id}`, payload),
  /** Выключатель: пользователь агента; админ выключает любого, включает —
   *  агента бота. Удаления агента нет. */
  setEnabled: (id: number, enabled: boolean) => http.post(`/agents/${id}/enabled`, { enabled }),
  /** Назначить/снять агента-админа: только глобальный админ. */
  setAdmin: (id: number, admin: boolean) => http.post(`/agents/${id}/admin`, { admin }),
  /** Назначить бота суперадмином кластера (вместо прежнего) или снять: только
   *  глобальный админ. */
  setSuperadmin: (id: number, superadmin: boolean) =>
    http.post(`/agents/${id}/superadmin`, { superadmin }),
  /** Назначить бота дежурным или снять с дежурства: только глобальный админ. */
  setDuty: (id: number, duty: boolean) => http.post(`/agents/${id}/duty`, { duty }),
};

const varUrl = (id: number, secret: boolean, name: string) =>
  `/projects/${id}/${secret ? 'secrets' : 'env'}/${encodeURIComponent(name)}`;

export const projectApi = {
  /** Создать проект с командой, где состоит автор (админу — любая). */
  create: async (name: string, teamId: number) =>
    (await http.post<{ id: number }>('/projects', { name, team_id: teamId })).data,
  /** Переименовать проект: только админ. */
  rename: (id: number, name: string) => http.patch(`/projects/${id}`, { name }),
  /** Кто, когда и что изменил в проекте; последние правки — первыми. */
  history: async (id: number) =>
    (await http.get<ProjectHistoryEntry[]>(`/projects/${id}/history`)).data,
  /** Добавить и убрать команду проекта: только глобальный админ; последнюю
   *  команду ядро не убирает. */
  addTeam: (id: number, teamId: number) => http.post(`/projects/${id}/teams`, { team_id: teamId }),
  removeTeam: (id: number, teamId: number) => http.delete(`/projects/${id}/teams/${teamId}`),
  /** Завести проекту git-репозиторий в ядре: только админ. */
  createGit: (id: number) => http.post(`/projects/${id}/git`, {}),
  /** Ветки репозитория в ядре и их последние коммиты. */
  branches: async (id: number) => (await http.get<ProjectBranches>(`/projects/${id}/git`)).data,
  /** Адрес внешнего репозитория и ключ: только админ. Ключ `undefined` —
   *  оставить прежний (для другого сервера ядро его сбросит), `''` — удалить. */
  setExternal: async (id: number, url: string, key?: string) =>
    (
      await http.patch<{ external_url: string | null; has_external_key: boolean }>(
        `/projects/${id}/external`,
        key === undefined ? { url } : { url, key },
      )
    ).data,
  /** Отправить ветку во внешний репозиторий: только админ. */
  push: (id: number, branch: string) => http.post(`/projects/${id}/external/push`, { branch }),
  /** Подтянуть ветку из внешнего репозитория (только перемоткой вперёд). */
  pull: (id: number, branch: string) => http.post(`/projects/${id}/external/pull`, { branch }),
  /** Переменные и секреты проекта (значение секрета — только админу). */
  env: async (id: number): Promise<ProjectVar[]> => (await http.get(`/projects/${id}/env`)).data,
  /** Что из переменных проекта сейчас на станциях (без значений). */
  envStations: async (id: number): Promise<StationEnv[]> =>
    (await http.get(`/projects/${id}/env-stations`)).data,
  /** Опубликованные приложения проекта; публикует и снимает их агент-админ. */
  apps: async (id: number): Promise<ProjectApp[]> => (await http.get(`/projects/${id}/apps`)).data,
  /** Заморозить или разморозить проект: только админ. */
  setFrozen: (id: number, frozen: boolean) => http.post(`/projects/${id}/frozen`, { frozen }),
  /** Задать и удалить переменную (член команды проекта) или секрет (только админ). */
  setVar: async (id: number, secret: boolean, name: string, value: string): Promise<EnvChanged> =>
    (await http.put(varUrl(id, secret, name), { value })).data,
  deleteVar: async (id: number, secret: boolean, name: string): Promise<EnvChanged> =>
    (await http.delete(varUrl(id, secret, name))).data,
};

/** Переменная или секрет проекта: значение секрета ядро отдаёт только админу. */
export interface ProjectVar {
  name: string;
  value: string | null;
  is_secret: boolean;
  /** Кто задал значение последним. */
  updated_by: string | null;
  updated_at: string;
}

/** Узнает ли об изменении агент-админ: `no_chat` — в проекте нет
 *  чата, куда может писать автор правки, `no_agent` — отвечать некому. */
export type EnvNotice = 'sent' | 'no_chat' | 'no_agent';

export interface EnvChanged {
  notice: EnvNotice;
}

/** Переменная на станции: то же значение, прежнее, ещё не передана, удалена из
 *  проекта, занята значением другого проекта, другое значение неизвестно чьё. */
export type StationVarState = 'current' | 'stale' | 'missing' | 'deleted' | 'other_project';

export interface StationEnv {
  workstation_id: number;
  vars: Array<{ name: string; state: StationVarState }>;
}

/** Опубликованное приложение: ссылка, где запущено и отвечает ли сейчас. */
export interface ProjectApp {
  name: string;
  url: string;
  workstation_id: number;
  port: number;
  responds: boolean;
}

export interface ProjectBranches {
  default_branch: string;
  branches: Array<{ name: string; commit: string; subject: string; author: string; date: string }>;
}

/** Запись истории проекта; `detail` — имя команды, переменной, ветки и т.п. */
export interface ProjectHistoryEntry {
  id: number;
  action:
    | 'created'
    | 'renamed'
    | 'team_added'
    | 'team_removed'
    | 'frozen'
    | 'unfrozen'
    | 'git_created'
    | 'external'
    | 'pushed'
    | 'pulled'
    | 'variable_set'
    | 'variable_deleted'
    | 'secret_set'
    | 'secret_deleted'
    | 'app_published'
    | 'app_unpublished';
  detail: string;
  actor_id: number;
  actor_name: string;
  /** Кто попросил: правку по его просьбе сделал суперадмин (`actor`). */
  asked_by_name?: string | null;
  created_at: string;
}

export const userApi = {
  /** Завести человека для локального входа (только админ): логин и пароль. */
  createUser: async (name: string, password: string) =>
    (await http.post<User>('/users/local', { name, password })).data,
  /** Завести бота (только админ): пользователь без входа, имя уникально. */
  createBot: async (name: string) => (await http.post<User>('/users', { name })).data,
  /** Активировать или деактивировать пользователя (только админ). */
  setActive: (id: number, active: boolean) => http.post(`/users/${id}/active`, { active }),
  /** Сменить пароль локальной учётки (только админ). */
  setPassword: (id: number, password: string) =>
    http.post(`/users/${id}/password`, { password }),
};

/** Вид каталога: скиллы или сокращения (и путь API, и путь страницы). */
export type CatalogKind = 'skills' | 'shortcuts';

export const catalogApi = {
  create: (kind: CatalogKind, name: string) => http.post(`/${kind}`, { name, content: '' }),
  update: (kind: CatalogKind, id: number, name: string, content: string) =>
    http.patch(`/${kind}/${id}`, { name, content }),
  remove: (kind: CatalogKind, id: number) => http.delete(`/${kind}/${id}`),
  /** Список «Удалённые». */
  deleted: async <T>(kind: CatalogKind) => (await http.get<T[]>(`/${kind}?deleted=1`)).data,
  history: async (kind: CatalogKind, id: number) =>
    (await http.get<CapabilityHistoryEntry[]>(`/${kind}/${id}/history`)).data,
};
