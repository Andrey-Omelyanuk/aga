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

  /** Как станцию называют агенты: имя пода `ws-<id>`. */
  get handle(): string {
    return `ws-${this.id}`;
  }
}
