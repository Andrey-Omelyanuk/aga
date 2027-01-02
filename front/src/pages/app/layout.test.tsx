import { beforeEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import AppLayout from './layout';
import preferences from '@/services/preferences';
import { renderLoaded } from '@/test/render';

// Список проектов, каким его видит макет: тест задаёт исход загрузки.
let activeProject: number | undefined;
let projects: { items: unknown[]; error?: string; ready: () => Promise<boolean> };

vi.mock('@/utils/mobx', () => ({
  useQueryCacheSync: () => [projects],
  useObjectInput: () => ({ value: activeProject }),
}));
vi.mock('@/utils/useMobX_ORM', () => ({ default: () => {} }));
vi.mock('@/services/me', () => ({ default: { init: async () => {}, show_login: false } }));
vi.mock('@/services/pub-sub', () => ({ default: { init: async () => {} } }));
vi.mock('@/components/core/AppSidebar', () => ({ AppSidebar: () => null }));
vi.mock('@/components/core/BotLoginWarning', () => ({ BotLoginWarning: () => null }));
vi.mock('@/components/core/Toaster', () => ({ Toaster: () => null }));
vi.mock('./login', () => ({ default: () => null }));

const Address = () => <p>{useLocation().pathname}</p>;

async function openChat() {
  const { container } = await renderLoaded(
    <MemoryRouter initialEntries={['/chat/7']}>
      <Routes>
        <Route element={<AppLayout />}>
          <Route path="*" element={<Address />} />
        </Route>
      </Routes>
    </MemoryRouter>,
  );
  return container.textContent;
}

describe('макет: чат без проектов', () => {
  beforeEach(() => {
    projects = { items: [], ready: async () => true };
    activeProject = undefined;
  });

  it('список не загрузился — адрес чата остаётся', async () => {
    projects.error = 'Request failed with status code 503';
    expect(await openChat()).toBe('/chat/7');
  });

  it('проекты есть — остаётся в чате', async () => {
    projects.items = [{}];
    expect(await openChat()).toBe('/chat/7');
  });
});

describe('макет: последний проект', () => {
  beforeEach(() => {
    projects = { items: [{ id: 1 }, { id: 2 }], ready: async () => true };
    preferences.load({ project: 1 });
  });

  it('открытый проект запоминается', async () => {
    activeProject = 2;
    await openChat();
    expect(preferences.get('project')).toBe(2);
  });

  it('чужой номер в адресе прежний проект не затирает', async () => {
    activeProject = 99;
    await openChat();
    expect(preferences.get('project')).toBe(1);
  });
});
