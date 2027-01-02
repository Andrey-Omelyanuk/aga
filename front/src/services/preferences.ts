import { makeAutoObservable } from 'mobx';
import http from './http';

type Value = boolean | number | string;

/** Настройки человека: язык, последний проект, что свёрнуто. Помнит ядро
 *  (`/users/me`), поэтому на другом его устройстве они те же. То, что зависит от
 *  самого устройства — тема, звук, ширина панели, — здесь не место: это localStorage. */
class Preferences {
  private values: Record<string, Value> = {};
  /** Чьи настройки, уже известно. До входа выбранное ждёт: сохранить его некому. */
  private loaded = false;

  constructor() {
    makeAutoObservable(this);
  }

  /** Настройки вошедшего — из ответа `/users/me`. Выбранное на странице входа
   *  новее сохранённого. */
  load(saved: Record<string, Value> = {}): void {
    const chosen = this.loaded ? {} : this.values;
    this.values = saved;
    this.loaded = true;
    for (const [name, value] of Object.entries(chosen)) this.set(name, value);
  }

  get<T extends Value>(name: string): T | undefined {
    return this.values[name] as T | undefined;
  }

  set(name: string, value: Value): void {
    if (this.values[name] === value) return;
    this.values[name] = value;
    if (this.loaded) void save(name, value);
  }
}

/** Не сохранилось — на этой странице выбор всё равно действует: уведомлять о такой
 *  мелочи незачем. */
async function save(name: string, value: Value): Promise<void> {
  try {
    await http.put(`/users/me/preferences/${name}`, { value });
  } catch {
    // Выбор останется до перезагрузки страницы.
  }
}

const preferences = new Preferences();
export default preferences;
