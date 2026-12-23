import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { MemoryRouter, useLocation, useNavigate } from 'react-router-dom';
import { NUMBER, ObjectInput, type Query } from 'mobx-model-ui';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AppContext } from '@/store-hooks';
import type { Project } from '@/models/project';
import { AppSidebar } from './AppSidebar';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const chats = [
  { id: 10, title: 'Бэкенд', state: 'OPEN', project_id: 1 },
  { id: 20, title: 'Мобильный', state: 'OPEN', project_id: 2 },
  { id: 30, title: 'Для всех', state: 'OPEN', project_id: 0 },
];
vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: chats, load: vi.fn() }, Promise.resolve(true)],
}));

let place = '';
let navigate: ReturnType<typeof useNavigate>;
const Probe = () => {
  const location = useLocation();
  navigate = useNavigate();
  place = location.pathname + location.search;
  return null;
};

async function renderAt(url: string, project?: number) {
  const activeProject = new ObjectInput(NUMBER(), {
    options: {
      items: [
        { id: 1, name: 'backend' },
        { id: 2, name: 'mobile' },
      ],
    } as unknown as Query<Project>,
  }) as ObjectInput<Project>;
  if (project !== undefined) activeProject.set(project);
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => {
    root.render(
      <AppContext.Provider value={{ activeProject }}>
        <MemoryRouter initialEntries={[url]}>
          <AppSidebar />
          <Probe />
        </MemoryRouter>
      </AppContext.Provider>,
    );
  });
  const rows = () => [...container.querySelectorAll<HTMLElement>('[data-testid="chat-row"]')];
  return {
    activeProject,
    rows,
    titles: () => rows().map((r) => r.textContent),
    unmount: () => act(() => root.unmount()),
  };
}

describe('AppSidebar: чаты', () => {
  beforeEach(() => localStorage.clear());

  it('видны чаты проекта и общие; переход в чат сохраняет проект в адресе', async () => {
    const { rows, titles, unmount } = await renderAt('/chat?project=2', 2);
    expect(titles()).toHaveLength(2);
    expect(titles()[0]).toContain('Мобильный');
    expect(titles()[1]).toContain('Для всех');
    await act(async () => rows()[0].click());
    expect(place).toBe('/chat/20?project=2');
    unmount();
  });

  it('чат, открытый по ссылке, выбирает свой проект; дальше проект меняет человек', async () => {
    const { activeProject, titles, unmount } = await renderAt('/chat/20');
    expect(activeProject.value).toBe(2);
    expect(titles()[0]).toContain('Мобильный');
    await act(async () => activeProject.set(1));
    expect(activeProject.value).toBe(1);
    // Общий чат выбранный проект не меняет.
    await act(async () => navigate('/chat/30'));
    expect(activeProject.value).toBe(1);
    unmount();
  });
});
