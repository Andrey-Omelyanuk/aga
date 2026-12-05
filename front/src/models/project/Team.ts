import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Роль в команде: админ меняет состав и роли, участник работает в проектах. */
export type TeamRole = 'admin' | 'member';

export interface TeamMember {
  user_id: number;
  name: string;
  role: TeamRole;
}

export interface TeamProject {
  id: number;
  git_url: string;
}

/** Команда: пользователи с ролями. У проекта одна команда, команда ведёт
 *  много проектов; члены команды открывают сессии и пишут в чатах её проектов. */
@api('teams')
@model
export class Team extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field() members: TeamMember[] = [];
  @field() projects: TeamProject[] = [];

  roleOf(userId: number | undefined | null): TeamRole | null {
    if (userId == null) return null;
    return this.members.find((m) => m.user_id === userId)?.role ?? null;
  }
}
