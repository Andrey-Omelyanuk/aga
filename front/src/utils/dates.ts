import i18n from '@/i18n/config';

const DAY_MS = 24 * 60 * 60 * 1000;

/** Дата и время — для истории правок, где события разнесены по дням. */
export function formatDateTime(iso: string): string {
  return new Date(iso).toLocaleString(i18n.language);
}

/** Время реплики: часы и минуты. */
export function formatClock(iso: string): string {
  return new Date(iso).toLocaleTimeString(i18n.language, { hour: '2-digit', minute: '2-digit' });
}

/** Место в ролике: «0:07», «1:02:03». */
export function formatPlayTime(seconds: number): string {
  const total = Math.floor(seconds);
  const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
  const two = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}

/** Полночь дня по местному времени — ключ дня. */
export function dayOf(iso: string | number | Date): number {
  return new Date(iso).setHours(0, 0, 0, 0);
}

/** Сколько календарных дней назад был этот день (0 — сегодня). */
export function daysAgo(iso: string, now: Date = new Date()): number {
  return Math.round((dayOf(now) - dayOf(iso)) / DAY_MS);
}

/** День реплики: «23 декабря», прошлые годы — с годом. */
export function formatDay(iso: string, now: Date = new Date()): string {
  const date = new Date(iso);
  return date.toLocaleDateString(i18n.language, {
    day: 'numeric',
    month: 'long',
    year: date.getFullYear() === now.getFullYear() ? undefined : 'numeric',
  });
}

/** Когда это будет: «30 дек., 09:00», другой год — с годом. */
export function formatMoment(iso: string, now: Date = new Date()): string {
  const date = new Date(iso);
  return date.toLocaleString(i18n.language, {
    day: 'numeric',
    month: 'short',
    year: date.getFullYear() === now.getFullYear() ? undefined : 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/** День недели коротко («пн»); 0 — воскресенье. */
export function formatWeekday(day: number): string {
  // 4 января 1970 года — воскресенье.
  const date = new Date(Date.UTC(1970, 0, 4 + day));
  return date.toLocaleDateString(i18n.language, { weekday: 'short', timeZone: 'UTC' });
}

/** Короткая отметка в списке: сегодня — время, раньше — «19 дек.». */
export function formatShort(iso: string, now: Date = new Date()): string {
  if (daysAgo(iso, now) <= 0) return formatClock(iso);
  return new Date(iso).toLocaleDateString(i18n.language, { day: 'numeric', month: 'short' });
}
