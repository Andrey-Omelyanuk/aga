import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { createRoot } from 'react-dom/client';
import AppLayout from './layout';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Список проектов, каким его видит макет: тест задаёт исход загрузки.
let projects: { items: unknown[]; error?: string; ready: () => Promise<boolean> };

vi.mock('@/utils/mobx', () => ({
  useQueryCacheSync: () => [projects],
  useObjectInput: () => ({ value: undefined }),
}));
vi.mock('@/utils/useMobX_ORM', () => ({ default: () => {} }));
vi.mock('@/services/me', () => ({ default: { init: async () => {}, show_login: false } }));
vi.mock('@/services/pub-sub', () => ({ default: { init: async () => {} } }));
vi.mock('@/models/project', () => ({ Project: class Project {} }));
vi.mock('@/components/core/AppSidebar', () => ({ AppSidebar: () => null }));
vi.mock('@/components/core/BotLoginWarning', () => ({ BotLoginWarning: () => null }));
vi.mock('@/components/core/Toaster', () => ({ Toaster: () => null }));
vi.mock('./login', () => ({ default: () => null }));

const Address = () => <p>{useLocation().pathname}</p>;

async function openChat() {
  const box = document.createElement('div');
  await act(async () => {
    createRoot(box).render(
      <MemoryRouter initialEntries={['/chat/7']}>
        <Routes>
          <Route element={<AppLayout />}>
            <Route path="*" element={<Address />} />
          </Route>
        </Routes>
      </MemoryRouter>,
    );
  });
  return box.textContent;
}

describe('макет: чат без проектов', () => {
  beforeEach(() => {
    projects = { items: [], ready: async () => true };
  });

  it('проектов нет — уводит из чата в проекты', async () => {
    expect(await openChat()).toBe('/config/projects');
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
