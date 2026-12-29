import http from '@/services/http';

/** Задачи чата по расписанию. Ставит их бот по просьбе в чате; человек может
 *  только отменить, поэтому создания и правок здесь нет. */

/** Почему задача не запускается. */
export type TaskBlocked =
  | 'archived'
  | 'project_frozen'
  /** Автора чата нет в командах проекта. */
  | 'chat_frozen'
  /** Попросивший больше не может писать в чат. */
  | 'asker_gone'
  /** Бот задачи больше не отвечает попросившему. */
  | 'agent_silent';

export interface ScheduledTask {
  id: number;
  /** Нить задачи. */
  chat_id: number;
  title: string;
  /** Что приходит боту при каждом запуске. */
  text: string;
  asked_by_name: string;
  agent_name: string;
  /** Как часто: число минут, `day`, `month` или дни недели (`mon,wed`); null —
   *  один раз. */
  every: string | null;
  /** Дни недели — по часам попросившего: сдвиг от UTC в минутах. */
  utc_offset: number;
  /** Следующий запуск, UTC; null — больше не будет. */
  next_at: string | null;
  /** Бот сейчас работает по ней. */
  running: boolean;
  blocked: TaskBlocked | null;
  /** Разовая, чьё время прошло, пока запустить её было нельзя. */
  missed: boolean;
}

export type Rhythm =
  | { kind: 'once' | 'day' | 'month' }
  | { kind: 'minutes' | 'hours'; count: number }
  /** Дни недели, 0 — воскресенье, как у `Date.getDay()`. */
  | { kind: 'weekdays'; days: number[] };

const DAYS = ['sun', 'mon', 'tue', 'wed', 'thu', 'fri', 'sat'];

/** Как часто задача запускается — по часам смотрящего. */
export function rhythmOf({ every, utc_offset, next_at }: ScheduledTask): Rhythm {
  if (every === null) return { kind: 'once' };
  if (every === 'day' || every === 'month') return { kind: every };
  const minutes = Number(every);
  if (minutes) {
    return minutes % 60 === 0
      ? { kind: 'hours', count: minutes / 60 }
      : { kind: 'minutes', count: minutes };
  }
  // «По понедельникам в 1:00» у того, кто живёт западнее, — ещё воскресенье.
  const at = next_at ? new Date(next_at) : new Date();
  const theirs = new Date(at.getTime() + utc_offset * 60_000).getUTCDay();
  const shift = at.getDay() - theirs + 7;
  const days = every.split(',').map((day) => (DAYS.indexOf(day) + shift) % 7);
  // Неделя начинается с понедельника.
  return { kind: 'weekdays', days: days.sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7)) };
}

export const scheduleApi = {
  /** Любой, кто пишет в чате. Начатый прогон отмена не обрывает. */
  cancel: (id: number) => http.post(`/scheduled-tasks/${id}/cancel`, {}),
};
