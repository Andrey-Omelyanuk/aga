import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Проект: имя и команда (team_id). Удаления нет — админ замораживает. Git-репозиторий в ядре необязателен —
 *  его заводит админ; внешний репозиторий (адрес и ключ) ведёт админ, ключ
 *  наружу не отдаётся — виден только признак `has_external_key`. */
@api('projects')
@model
export class Project extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(NUMBER()) team_id: number | null = null;
  @field() has_git: boolean = false;
  /** Путь git-репозитория в ядре (`/git/<id>.git`), если он есть. */
  @field() git_path: string | null = null;
  @field() external_url: string | null = null;
  @field() has_external_key: boolean = false;
  /** Замороженный проект только читают (заморозку ведёт админ). */
  @field() frozen: boolean = false;
}
