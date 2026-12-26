import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Станция: под/контейнер, выделенный команде. Работают на ней агенты этой
 *  команды: агент-админ — от root, обычный — только в выданных папках. */
@api('workstations')
@model
export class Workstation extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(STRING()) state!: string;
  @field(STRING()) description: string = '';
  /** Команда станции; null — ничья. */
  @field(STRING()) team_name: string | null = null;

  get isReady(): boolean {
    return this.state === 'ready';
  }

  /** Отображаемое имя space: служебный префикс `ws-` в UI — `space-`. */
  get displayName(): string {
    return this.name.replace(/^ws-/, 'space-');
  }

  /** Как станцию называют в интерфейсе: `space-<id>`. */
  get handle(): string {
    return `space-${this.id}`;
  }
}
