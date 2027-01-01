import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Член команды: ролей внутри команды нет, только членство. `kind` — вид
 *  пользователя (бота интерфейс помечает значком). */
export interface TeamMember {
  user_id: number;
  name: string;
  kind: string;
}

export interface TeamProject {
  id: number;
  name: string;
}

/** Запись истории состава команды: кто (`actor`), когда и кого (`user`)
 *  добавил или убрал. Имена — снимок на момент правки. */
export interface TeamHistoryEntry {
  id: number;
  action: 'added' | 'removed';
  user_id: number;
  user_name: string;
  actor_id: number;
  actor_name: string;
  /** Кто попросил: правку по его просьбе сделал суперадмин (`actor`). */
  asked_by_name?: string | null;
  created_at: string;
}

/** Команда: её члены. Команда ведёт много проектов, у проекта — одна или
 *  несколько команд; члены команды открывают сессии и пишут в чатах её проектов. Создаёт
 *  команду и ведёт её состав только глобальный админ. */
@api('teams')
@model
export class Team extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field() members: TeamMember[] = [];
  @field() projects: TeamProject[] = [];

  hasMember(userId: number | undefined | null): boolean {
    if (userId == null) return false;
    return this.members.some((m) => m.user_id === userId);
  }
}
