import type { ScheduledTask } from '@/models/chat';

/** Задача для тестов и историй Storybook — какой её отдаёт ядро. */
export const scheduledTask = (
  id: number,
  title: string,
  extra: Partial<ScheduledTask> = {},
): ScheduledTask => ({
  id,
  chat_id: 9,
  title,
  text: 'Открой сайт и проверь, что он отвечает. Всё хорошо — так и напиши.',
  asked_by_name: 'alice',
  agent_name: 'backend',
  every: '60',
  utc_offset: 180,
  next_at: '2030-01-01T09:00:00Z',
  running: false,
  blocked: null,
  missed: false,
  ...extra,
});
