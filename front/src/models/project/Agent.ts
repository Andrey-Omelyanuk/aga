import { Model, model, field, id, BOOLEAN, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Агент: привязан к пользователю и отвечает на сообщения для него от его
 *  имени. Пользователь про агента не знает — связь живёт у агента (user_id,
 *  у пользователя не больше одного агента). Обычно под агента заводят
 *  отдельного пользователя (учётка Keycloak без пароля); агента человека
 *  включают вместо него, пока тот недоступен (enabled). Привязку и настройки
 *  меняет только админ; включает и выключает — ещё и сам пользователь. */
@api('agents')
@model
export class Agent extends Model {
  @id(NUMBER()) id!: number;
  @field(NUMBER()) user_id!: number;
  /** Имя пользователя агента (только для показа). */
  @field(STRING()) user_name!: string;
  @field(STRING()) description!: string;
  @field(NUMBER()) max_iterations!: number;
  /** Подключение к LLM; нет — дефолтная LLM со страницы «LLM». */
  @field() llm_id: number | null = null;
  /** Скиллы каталога по имени (агент берёт их последнее содержимое). */
  @field() skills: string[] = [];
  /** MCP-серверы каталога по имени. */
  @field() mcp: string[] = [];
  @field(BOOLEAN()) enabled!: boolean;
  /** Админ команды: root на станциях своих команд и раздача доступа к папкам. */
  @field(BOOLEAN()) is_admin: boolean = false;
  /** Суперадмин кластера: один на стенд, только на боте. */
  @field(BOOLEAN()) is_superadmin: boolean = false;
  /** Дежурный: отвечает на сообщения без обращения; только на боте. */
  @field(BOOLEAN()) is_duty: boolean = false;
}

/** Тело создания/правки агента (настройки целиком). */
export interface AgentPayload {
  user_id: number;
  description: string;
  max_iterations: number;
  llm_id: number | null;
  skills: string[];
  mcp: string[];
  enabled: boolean;
}
