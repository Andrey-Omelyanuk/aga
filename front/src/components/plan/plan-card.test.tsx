import { MemoryRouter } from 'react-router-dom';
import { beforeEach, expect, it, vi } from 'vitest';
import http from '@/services/http';
import type { Plan } from '@/models/plan';
import { button, click, press, renderLoaded } from '@/test/render';
import { formatDateTime } from '@/utils/dates';
import { plan, planEntry, planItem } from './fixtures';
import { PlanCard } from './PlanCard';

vi.mock('@/services/http', () => ({ default: { get: vi.fn(), post: vi.fn() } }));
// Имена и числа приходят в строки параметрами: их и проверяем.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, params?: object) => (params ? `${key} ${JSON.stringify(params)}` : key),
  }),
  initReactI18next: { type: '3rdParty', init: vi.fn() },
}));

const onChanged = vi.fn();

async function show(shown: Plan) {
  const { container } = await renderLoaded(
    <MemoryRouter>
      <PlanCard plan={shown} onChanged={onChanged} />
    </MemoryRouter>,
  );
  return container;
}

const itemsOf = (container: Element) => [...container.querySelectorAll('[data-testid="plan-item"]')];

beforeEach(() => {
  onChanged.mockReset();
  vi.mocked(http.get).mockReset();
  vi.mocked(http.post).mockReset();
  vi.mocked(http.post).mockResolvedValue({});
});

it('член команды проекта отменяет открытый план кнопкой, подтвердив это', async () => {
  const container = await show(plan(1, 'Вход'));
  await press(container, 'plans.cancel');
  expect(http.post).not.toHaveBeenCalled();
  await press(document, 'plans.keep');
  expect(http.post).not.toHaveBeenCalled();

  await press(container, 'plans.cancel');
  await press(document.querySelector('[role="dialog"]')!, 'plans.cancel');
  expect(http.post).toHaveBeenCalledWith('/plans/1/cancel', {});
  expect(onChanged).toHaveBeenCalled();
});

it('у плана, который отменить нельзя, кнопки отмены нет', async () => {
  const container = await show(plan(1, 'Вход', { can_cancel: false }));
  expect(button(container, 'plans.cancel')).toBeUndefined();
});

it('в интерфейсе нельзя изменить пункты плана и отметить их сделанными', async () => {
  const container = await show(plan(1, 'Вход'));
  // Кроме истории и отмены нажимать нечего, а отметка пункта — картинка.
  expect([...container.querySelectorAll('button')].map((b) => b.textContent)).toEqual([
    'plans.history',
    'plans.cancel',
  ]);
  expect(container.querySelector('input, textarea, [contenteditable], [role="checkbox"]')).toBeNull();
  expect(itemsOf(container).map((i) => i.querySelector('[role="img"]')!.getAttribute('aria-label'))).toEqual([
    'plans.itemDone',
    'plans.itemNotDone',
  ]);
});

it('у пункта видно, кто его попросил и когда', async () => {
  const asked_at = '2026-09-06T10:00:00Z';
  const container = await show(
    plan(1, 'Вход', { items: [planItem(11, 'Проверить SSO', { asked_by_name: 'bob', asked_at })] }),
  );
  const [item] = itemsOf(container);
  expect(item.textContent).toContain('bob');
  expect(item.querySelector('time')!.dateTime).toBe(asked_at);
  expect(item.querySelector('time')!.title).toBe(formatDateTime(asked_at));
});

it('ссылка у пункта ведёт на сообщение, из которого он появился', async () => {
  const container = await show(
    plan(1, 'Вход', { project_id: 3, items: [planItem(11, 'SSO', { chat_id: 42, message_id: 17 })] }),
  );
  expect(itemsOf(container)[0].querySelector('a')!.getAttribute('href')).toBe('/chat/42?project=3#msg-17');
});

it('у пункта из удалённого чата вместо ссылки написано, что чат удалён', async () => {
  const container = await show(plan(1, 'Вход', { items: [planItem(11, 'SSO', { chat_id: null })] }));
  const [item] = itemsOf(container);
  expect(item.querySelector('a')).toBeNull();
  expect(item.textContent).toContain('plans.chatDeleted');
});

it('у плана видно, сколько пунктов сделано', async () => {
  const items = [planItem(11, 'раз', { done: true }), planItem(12, 'два', { done: true }), planItem(13, 'три')];
  const container = await show(plan(1, 'Вход', { items }));
  expect(container.textContent).toContain('plans.progress {"done":2,"total":3}');
});

it('в истории плана видны все правки: кто попросил, какой агент сделал и из какого чата', async () => {
  vi.mocked(http.get).mockResolvedValue({
    data: [
      planEntry(3, 'item_removed', 'Проверить SSO', { chat_title: 'Созвон', chat_id: 43, message_id: 9 }),
      planEntry(2, 'item_added', 'Проверить SSO', { asked_by_name: 'bob', chat_id: null, chat_title: null }),
      planEntry(1, 'created', 'Вход'),
    ],
  });
  const container = await show(plan(1, 'Вход'));
  expect(http.get).not.toHaveBeenCalled();
  await press(container, 'plans.history');
  expect(http.get).toHaveBeenCalledWith('/plans/1/history');

  const entries = [...container.querySelectorAll('[data-testid="plan-history-entry"]')];
  expect(entries).toHaveLength(3);
  // Убранный пункт из плана пропал, а в истории он есть.
  expect(entries[0].textContent).toContain('@backend: plans.log.itemRemoved Проверить SSO');
  expect(entries[0].textContent).toContain('plans.askedBy {"name":"alice"}');
  expect(entries[0].querySelector('a')!.textContent).toBe('Созвон');
  expect(entries[0].querySelector('a')!.getAttribute('href')).toBe('/chat/43?project=1#msg-9');
  expect(entries[1].textContent).toContain('plans.askedBy {"name":"bob"}');
  expect(entries[1].textContent).toContain('plans.chatDeleted');
});

it('в истории плана видно, кто отменил его кнопкой', async () => {
  vi.mocked(http.get).mockResolvedValue({
    data: [
      planEntry(2, 'cancelled', '', {
        actor_name: 'bob', asked_by_name: null, chat_id: null, chat_title: null, message_id: null,
      }),
    ],
  });
  const container = await show(plan(1, 'Вход', { state: 'cancelled', cancelled_by: 'bob', can_cancel: false }));
  expect(container.textContent).toContain('plans.cancelledBy {"name":"bob"}');
  await click(button(container, 'plans.history')!);
  const entry = container.querySelector('[data-testid="plan-history-entry"]')!;
  expect(entry.textContent).toContain('@bob: plans.log.cancelled');
  expect(entry.textContent).toContain('plans.byButton');
  expect(entry.textContent).not.toContain('plans.chatDeleted');
});
