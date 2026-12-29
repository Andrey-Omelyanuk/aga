import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import http from '@/services/http';
import type { ScheduledTask } from '@/models/chat';
import { button, press, renderLoaded } from '@/test/render';
import { formatMoment, formatWeekday } from '@/utils/dates';
import { scheduledTask } from './fixtures';
import { TaskCard } from './TaskCard';

vi.mock('@/services/http', () => ({ default: { get: vi.fn(), post: vi.fn() } }));
// Имена, время и числа приходят в строки параметрами: их и проверяем.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, params?: object) =>
      params ? `${key}(${Object.values(params).join(' | ')})` : key,
  }),
  initReactI18next: { type: '3rdParty', init: vi.fn() },
}));

const onChanged = vi.fn();

/** Карточка в часовом поясе того, кто на неё смотрит. */
async function show(extra: Partial<ScheduledTask> = {}, { zone = 'UTC', canCancel = true } = {}) {
  vi.stubEnv('TZ', zone);
  const { container } = await renderLoaded(
    <TaskCard
      task={scheduledTask(1, 'Сайт', extra)}
      canCancel={canCancel}
      onOpenThread={() => {}}
      onChanged={onChanged}
    />,
  );
  return container;
}

beforeEach(() => {
  onChanged.mockReset();
  vi.mocked(http.post).mockReset();
  vi.mocked(http.post).mockResolvedValue({});
});
afterEach(() => {
  vi.unstubAllEnvs();
});

it('у задачи видно, когда следующий запуск', async () => {
  const next_at = '2030-01-01T09:00:00Z';
  const time = (await show({ next_at })).querySelector('time')!;
  expect(time.dateTime).toBe(next_at);
  expect(time.textContent).toBe(formatMoment(next_at));
});

it('у задачи видно, кто её попросил', async () => {
  const container = await show({ asked_by_name: 'bob', agent_name: 'backend' });
  expect(container.textContent).toContain('schedule.people(bob | backend)');
});

it('время запуска каждый видит в своём часовом поясе', async () => {
  // Просили «по понедельникам в 1:00» в Москве — это 22:00 воскресенья в UTC.
  const task = { every: 'mon', utc_offset: 180, next_at: '2030-01-06T22:00:00Z' };
  const inMoscow = (await show(task, { zone: 'Europe/Moscow' })).textContent;
  expect(inMoscow).toContain(`schedule.at(${formatWeekday(1)} | 01:00`);
  const inLondon = (await show(task, { zone: 'Europe/London' })).textContent;
  expect(inLondon).toContain(`schedule.at(${formatWeekday(0)} | 22:00`);
});

it('будни того, кто попросил, у смотрящего могут быть другими днями', async () => {
  const task = { every: 'mon,tue,wed,thu,fri', utc_offset: 180, next_at: '2030-01-06T22:00:00Z' };
  expect((await show(task, { zone: 'Europe/Moscow' })).textContent).toContain('schedule.workdays');
  const days = [1, 2, 3, 4, 0].map(formatWeekday).join(', ');
  expect((await show(task, { zone: 'UTC' })).textContent).toContain(`schedule.at(${days} | `);
});

it.each([
  [null, 'schedule.once'],
  ['60', 'schedule.everyHour'],
  ['180', 'schedule.everyHours(3)'],
  ['1', 'schedule.everyMinute'],
  ['90', 'schedule.everyMinutes(90)'],
  ['day', 'schedule.at(schedule.everyDay | '],
  ['month', 'schedule.at(schedule.everyMonth | '],
])('видно, как часто запускается задача: %s', async (every, text) => {
  expect((await show({ every })).textContent).toContain(text);
});

it('у задачи, которая не запускается, видна причина', async () => {
  const reason = async (extra: Partial<ScheduledTask>) =>
    (await show(extra)).querySelector('[data-testid="task-blocked"]')?.textContent;
  expect(await reason({ blocked: 'archived' })).toContain('schedule.blockedArchived');
  expect(await reason({ blocked: 'project_frozen' })).toContain('schedule.blockedProject');
  expect(await reason({ blocked: 'chat_frozen' })).toContain('schedule.blockedChat');
  expect(await reason({ blocked: 'asker_gone' })).toContain('schedule.blockedAsker(alice');
  expect(await reason({ blocked: 'agent_silent' })).toContain('schedule.blockedAgent(alice | backend');
  expect(await reason({})).toBeUndefined();
});

it('пропущенная разовая задача говорит об этом', async () => {
  const container = await show({ every: null, next_at: null, missed: true });
  expect(container.textContent).toContain('schedule.missedReason');
  expect(container.querySelector('time')).toBeNull();
});

it('видно, что бот сейчас работает по задаче', async () => {
  expect((await show({ running: true })).textContent).toContain('schedule.running');
  expect((await show()).textContent).not.toContain('schedule.running');
});

it('любой, кто пишет в чате, отменяет задачу кнопкой, подтвердив это', async () => {
  const container = await show();
  await press(container, 'schedule.cancel');
  await press(document, 'schedule.keep');
  expect(http.post).not.toHaveBeenCalled();

  await press(container, 'schedule.cancel');
  await press(document.querySelector('[role="dialog"]')!, 'schedule.cancel');
  expect(http.post).toHaveBeenCalledWith('/scheduled-tasks/1/cancel', {});
  expect(onChanged).toHaveBeenCalled();
});

it('у того, кто в чате не пишет, кнопки отмены нет', async () => {
  expect(button(await show({}, { canCancel: false }), 'schedule.cancel')).toBeUndefined();
});
