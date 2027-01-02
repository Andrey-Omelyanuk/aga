import { Model, model, field, id, NUMBER, STRING } from 'mobx-model-ui';
import { api } from '@/services/http-adapter';

/** Вид пользователя «бот»: заведён админом прямо в aga, входа у него нет. */
export function isBotKind(kind: string | null | undefined): boolean {
  return kind === 'bot';
}

/** Пользователь aga: локальная учётка (логин/пароль), человек из
 *  опционального SSO или бот (`kind = 'bot'`) — его заводит админ прямо в
 *  aga, входа у бота нет. Имена уникальны. Деактивированный (`active = false`)
 *  входит и читает, но никуда не пишет, и его агент молчит; активирует и
 *  деактивирует только админ. Забаненному (`banned`) после неверных паролей
 *  подряд закрыт вход; снимает бан тоже админ. */
@api('users')
@model
export class User extends Model {
  @id(NUMBER()) id!: number;
  @field(STRING()) name!: string;
  @field(STRING()) kind!: string;
  @field() is_super_user: boolean = false;
  @field() active: boolean = true;
  @field() banned: boolean = false;

  get isBot(): boolean {
    return isBotKind(this.kind);
  }
}