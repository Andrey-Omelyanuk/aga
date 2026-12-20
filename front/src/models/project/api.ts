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

export const llmApi = {
  create: (payload: LlmPayload) => http.post('/llms', payload),
  update: (id: number, payload: LlmPayload) => http.patch(`/llms/${id}`, payload),
  remove: (id: number) => http.delete(`/llms/${id}`),
  /** Дефолтная LLM: id подключения или null — снять выбор. */
  setDefault: (llmId: number | null) => http.post('/settings/llm-default', { llm_id: llmId }),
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
};

export const projectApi = {
  /** Сменить команду проекта: только глобальный админ. */
  setTeam: (id: number, teamId: number) => http.post(`/projects/${id}/team`, { team_id: teamId }),
  /** Завести проекту git-репозиторий в ядре: только админ. */
  createGit: (id: number) => http.post(`/projects/${id}/git`, {}),
  /** Адрес внешнего репозитория и ключ: только админ. Ключ `undefined` —
   *  оставить прежний, `''` — удалить. */
  setExternal: (id: number, url: string, key?: string) =>
    http.patch(`/projects/${id}/external`, key === undefined ? { url } : { url, key }),
  /** Отправить ветку во внешний репозиторий: только админ. */
  push: (id: number, branch: string) => http.post(`/projects/${id}/external/push`, { branch }),
  /** Подтянуть ветку из внешнего репозитория (только перемоткой вперёд). */
  pull: (id: number, branch: string) => http.post(`/projects/${id}/external/pull`, { branch }),
  /** Переменные и секреты проекта (у секрета значения нет). */
  env: async (id: number): Promise<ProjectVar[]> => (await http.get(`/projects/${id}/env`)).data,
  /** Заморозить или разморозить проект: только админ. */
  setFrozen: (id: number, frozen: boolean) => http.post(`/projects/${id}/frozen`, { frozen }),
  /** Задать переменную: член команды проекта. */
  setVariable: (id: number, name: string, value: string) =>
    http.put(`/projects/${id}/env/${encodeURIComponent(name)}`, { value }),
  /** Задать секрет: только админ. */
  setSecret: (id: number, name: string, value: string) =>
    http.put(`/projects/${id}/secrets/${encodeURIComponent(name)}`, { value }),
};

/** Переменная или секрет проекта: значение секрета ядро не отдаёт. */
export interface ProjectVar {
  name: string;
  value: string | null;
  is_secret: boolean;
}

/** Причина отказа ядра текстом (операции с внешним репозиторием). */
export function errorText(e: unknown): string {
  const data = (e as { response?: { data?: unknown } })?.response?.data;
  return typeof data === 'string' ? data.trim() : '';
}

export const userApi = {
  /** Завести человека для локального входа (только админ): логин и пароль. */
  createUser: async (name: string, password: string, isSuperUser = false) =>
    (await http.post<User>('/users/local', { name, password, is_super_user: isSuperUser })).data,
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
