import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { NUMBER, ObjectInput, type Query } from 'mobx-model-ui';
import { beforeEach, expect, it, vi } from 'vitest';
import { plan } from '@/components/plan/fixtures';
import type { Plan } from '@/models/plan';
import type { Project } from '@/models/project';
import http from '@/services/http';
import type { PubSubEvent } from '@/services/pub-sub';
import { AppContext } from '@/store-hooks';
import { button, field, renderLoaded, type } from '@/test/render';
import PlansPage from './plans';

let emit: (event: PubSubEvent) => void;
vi.mock('@/services/pub-sub', () => ({
  default: {
    on_event: (h: typeof emit) => {
      emit = h;
      return () => {};
    },
  },
}));
vi.mock('@/services/http', () => ({ default: { get: vi.fn(), post: vi.fn() } }));

/** Что отвечает ядро. */
let plans: Plan[];

async function open() {
  const activeProject = new ObjectInput(NUMBER(), {
    options: {
      items: [
        { id: 1, name: 'backend' },
        { id: 2, name: 'mobile' },
      ],
    } as unknown as Query<Project>,
  }) as ObjectInput<Project>;
  // В сайдбаре проект выбран всегда: на отбор страницы он не влияет.
  activeProject.set(1);
  const { container } = await renderLoaded(
    <AppContext.Provider value={{ activeProject }}>
      <MemoryRouter>
        <PlansPage />
      </MemoryRouter>
    </AppContext.Provider>,
  );
  return container;
}

const cards = (container: Element) => [...container.querySelectorAll('[data-testid="plan"]')];
const lastFilter = () => vi.mocked(http.get).mock.lastCall![1]!.params;

beforeEach(() => {
  plans = [
    plan(3, 'Мобильный вход', { project_id: 2 }),
    plan(1, 'Вход'),
    plan(2, 'Старый план', { state: 'done', can_cancel: false }),
  ];
  vi.mocked(http.get).mockReset();
  vi.mocked(http.get).mockImplementation(async () => ({ data: plans }));
});

it('на странице «Планы» видны планы всех проектов, открытые первыми', async () => {
  const container = await open();
  expect(http.get).toHaveBeenCalledWith('/plans', { params: {} });
  expect(cards(container).map((c) => c.querySelector('h3')!.textContent)).toEqual([
    'Мобильный вход',
    'Вход',
    'Старый план',
  ]);
  expect(cards(container)[0].textContent).toContain('mobile');
  expect(cards(container)[1].textContent).toContain('backend');
  expect(cards(container)[2].textContent).toContain('plans.stateDone');
});

it('планы отбираются по проекту и состоянию', async () => {
  const container = await open();
  await act(async () => type(field(container, 'plans.project'), '2'));
  expect(lastFilter()).toEqual({ project: 2 });
  plans = [plan(4, 'Брошенный', { project_id: 2, state: 'cancelled' })];
  await act(async () => type(field(container, 'plans.state'), 'cancelled'));
  expect(lastFilter()).toEqual({ project: 2, state: 'cancelled' });
  expect(cards(container).map((c) => c.querySelector('h3')!.textContent)).toEqual(['Брошенный']);
});

it('на странице «Планы» нельзя создать план', async () => {
  plans = [];
  const container = await open();
  expect(container.textContent).toContain('plans.empty');
  expect(container.querySelector('button, input, textarea')).toBeNull();
});

it('изменение плана видно на странице «Планы» сразу', async () => {
  const container = await open();
  plans = [plan(1, 'Вход', { state: 'done', can_cancel: false })];
  await act(async () => emit({ type: 'chat', action: 'plan_changed', chat_id: 42 }));
  expect(cards(container)).toHaveLength(1);
  expect(button(container, 'plans.cancel')).toBeUndefined();
});
