import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Гость станции: работает на ней наравне с держателем, папок нет. */
export interface StationGuest {
  user_id: number;
  name: string;
  /** Вид гостя: у бота — значок у имени. */
  kind?: string;
}

/** Станция: поднимает человек, занимает агент. У станции один держатель
 *  (пользователь, которого обслуживает агент) и гости; описание пишут
 *  держатель и гости — что на станции стоит и для чего она годится. */
@api('workstations')
@model
export class Workstation extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(STRING()) state!: string;
  @field(STRING()) description: string = '';
  @field(NUMBER()) holder_id: number | null = null;
  @field(STRING()) holder_name: string | null = null;
  /** Вид держателя (`human`/`bot`). */
  @field() holder_kind: string | null = null;
  @field() guests: StationGuest[] = [];
  /** Проект, под который станцию заняли (его переменные и секреты — в
   *  окружении станции). */
  @field() project_id: number | null = null;
  @field() project_name: string | null = null;

  get isReady(): boolean {
    return this.state === 'ready';
  }

  /** Свободна — держателя нет. */
  get isFree(): boolean {
    return this.holder_id === null || this.holder_id === undefined;
  }

  /** Как станцию называют агенты: имя пода `ws-<id>`. */
  get handle(): string {
    return `ws-${this.id}`;
  }
}
