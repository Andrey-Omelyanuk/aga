import { useTranslation } from 'react-i18next';
import { rhythmOf, type ScheduledTask } from '@/models/chat';
import { formatClock, formatWeekday } from '@/utils/dates';

const WORKDAYS = '1,2,3,4,5';

/** Как часто запускается задача — словами и по часам смотрящего. */
export function useRhythm(task: ScheduledTask): string {
  const { t } = useTranslation();
  const rhythm = rhythmOf(task);
  // Нет следующего запуска — нет и времени: остаётся сам ритм.
  const at = (text: string) =>
    task.next_at ? t('schedule.at', { rhythm: text, time: formatClock(task.next_at) }) : text;
  switch (rhythm.kind) {
    case 'once':
      return t('schedule.once');
    case 'day':
      return at(t('schedule.everyDay'));
    case 'month':
      return at(t('schedule.everyMonth'));
    case 'hours':
      return rhythm.count === 1
        ? t('schedule.everyHour')
        : t('schedule.everyHours', { count: rhythm.count });
    case 'minutes':
      return rhythm.count === 1
        ? t('schedule.everyMinute')
        : t('schedule.everyMinutes', { count: rhythm.count });
    case 'weekdays':
      return at(
        rhythm.days.join() === WORKDAYS
          ? t('schedule.workdays')
          : rhythm.days.map(formatWeekday).join(', '),
      );
  }
}
