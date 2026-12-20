import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Станция: под/контейнер. Держателя и гостей нет; агент-админ заходит на
 *  любую станцию от root, обычный агент — только в выданные папки. */
@api('workstations')
@model
export class Workstation extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(STRING()) state!: string;
  @field(STRING()) description: string = '';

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
