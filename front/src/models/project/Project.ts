import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';
import preferences from '@/services/preferences';

/** Проект: имя и команды (team_ids). Удаления нет — админ замораживает. Git-репозиторий в ядре необязателен —
 *  его заводит админ; внешний репозиторий (адрес и ключ) ведёт админ, ключ
 *  наружу не отдаётся — виден только признак `has_external_key`. */
@api('projects')
@model
export class Project extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field() team_ids: number[] = [];
  @field() has_git: boolean = false;
  /** Путь git-репозитория в ядре (`/git/<id>.git`), если он есть. */
  @field() git_path: string | null = null;
  @field() external_url: string | null = null;
  @field() has_external_key: boolean = false;
  /** Замороженный проект только читают (заморозку ведёт админ). */
  @field() frozen: boolean = false;
  /** Проект настроек: без команд, ядро отдаёт его только админам. */
  @field() is_settings: boolean = false;
}

/** Первый проект людей. Проект настроек не в счёт: он есть и в пустой aga, а
 *  чаты команд в нём не открыть. */
export const firstProject = (projects: readonly Project[]): Project | undefined =>
  projects.find((p) => !p.is_settings);

/** Проект, с которого человек продолжает: открытый последним, на любом устройстве. */
export const lastProject = (projects: readonly Project[]): Project | undefined =>
  projects.find((p) => p.id === preferences.get('project')) ?? firstProject(projects);
