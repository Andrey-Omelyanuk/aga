import type { Plan, PlanEntry, PlanItem } from '@/models/plan';

/** Планы для тестов и историй Storybook — какими их отдаёт ядро. */

export const planItem = (id: number, text: string, extra: Partial<PlanItem> = {}): PlanItem => ({
  id,
  text,
  done: false,
  asked_by_name: 'alice',
  asked_at: '2026-09-06T10:00:00Z',
  chat_id: 42,
  message_id: 5,
  ...extra,
});

export const plan = (id: number, title: string, extra: Partial<Plan> = {}): Plan => ({
  id,
  project_id: 1,
  title,
  state: 'open',
  created_at: '2026-09-06T10:00:00Z',
  closed_at: null,
  cancelled_by: null,
  items: [planItem(id * 10 + 1, 'Починить вход', { done: true }), planItem(id * 10 + 2, 'Проверить SSO')],
  can_cancel: true,
  ...extra,
});

export const planEntry = (
  id: number,
  action: PlanEntry['action'],
  detail: string,
  extra: Partial<PlanEntry> = {},
): PlanEntry => ({
  id,
  action,
  detail,
  actor_name: 'backend',
  asked_by_name: 'alice',
  chat_id: 42,
  chat_title: 'Вход',
  message_id: 5,
  created_at: '2026-09-06T10:00:00Z',
  ...extra,
});
