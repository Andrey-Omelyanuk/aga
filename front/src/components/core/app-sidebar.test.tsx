import { act } from 'react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { NUMBER, ObjectInput, type Query } from 'mobx-model-ui';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AppContext } from '@/store-hooks';
import type { Project } from '@/models/project';
import { AppSidebar } from './AppSidebar';
import { renderLoaded } from '@/test/render';

const chats = [
  { id: 10, title: 'Бэкенд', state: 'OPEN', project_id: 1 },
  { id: 20, title: 'Мобильный', state: 'OPEN', project_id: 2 },
];
vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: chats, load: vi.fn() }, Promise.resolve(true)],
}));

let place = '';
const Probe = () => {
  const location = useLocation();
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
  const { container } = await renderLoaded(
    <AppContext.Provider value={{ activeProject }}>
      <MemoryRouter initialEntries={[url]}>
        <AppSidebar />
        <Probe />
      </MemoryRouter>
    </AppContext.Provider>,
  );
  const rows = () => [...container.querySelectorAll<HTMLElement>('[data-testid="chat-row"]')];
  return {
    container,
    activeProject,
    rows,
    titles: () => rows().map((r) => r.textContent),
  };
}

describe('AppSidebar: чаты', () => {
  beforeEach(() => localStorage.clear());

  it('видны чаты проекта; переход в чат сохраняет проект в адресе', async () => {
    const { rows, titles } = await renderAt('/chat?project=2', 2);
    expect(titles()).toHaveLength(1);
    expect(titles()[0]).toContain('Мобильный');
    await act(async () => rows()[0].click());
    expect(place).toBe('/chat/20?project=2');
  });

  it('чат, открытый по ссылке, выбирает свой проект; дальше проект меняет человек', async () => {
    const { activeProject, titles } = await renderAt('/chat/20');
    expect(activeProject.value).toBe(2);
    expect(titles()[0]).toContain('Мобильный');
    await act(async () => activeProject.set(1));
    expect(activeProject.value).toBe(1);
  });
});

it('меню настроек ведёт во все разделы, включая MCP и справку', async () => {
  const { container } = await renderAt('/config/projects');
  const links = [...container.querySelectorAll('nav a')].map((a) => a.getAttribute('href'));
  expect(links).toEqual([
    '/spaces',
    '/config/projects',
    '/config/users',
    '/config/teams',
    '/config/skills',
    '/config/shortcuts',
    '/config/llms',
    '/config/mcp',
    '/profile',
    '/config/help',
  ]);
});
