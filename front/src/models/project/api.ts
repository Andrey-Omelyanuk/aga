import http from '@/services/http';
import type { AgentPayload } from './Agent';
import type { TeamRole } from './Team';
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
  /** Создатель становится админом команды. */
  create: (name: string) => http.post('/teams', { name }),
  addMember: (teamId: number, userId: number, role: TeamRole) =>
    http.post(`/teams/${teamId}/members`, { user_id: userId, role }),
  setRole: (teamId: number, userId: number, role: TeamRole) =>
    http.patch(`/teams/${teamId}/members/${userId}`, { role }),
  removeMember: (teamId: number, userId: number) =>
    http.delete(`/teams/${teamId}/members/${userId}`),
};

export const agentApi = {
  /** Привязать агента к пользователю — только админ. */
  create: (payload: AgentPayload) => http.post('/agents', payload),
  /** Настройки заменяются целиком (PATCH). */
  update: (id: number, payload: AgentPayload) => http.patch(`/agents/${id}`, payload),
  remove: (id: number) => http.delete(`/agents/${id}`),
  /** Выключатель: пользователь агента или админ. */
  setEnabled: (id: number, enabled: boolean) => http.post(`/agents/${id}/enabled`, { enabled }),
};

export const projectApi = {
  /** Сменить команду проекта: админ команды проекта или глобальный админ. */
  setTeam: (id: number, teamId: number) => http.post(`/projects/${id}/team`, { team_id: teamId }),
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
