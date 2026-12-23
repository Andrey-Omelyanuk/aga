import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { Project, Team } from '@/models/project';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const teams = [
  { id: 1, name: 'core', hasMember: (id?: number) => id === 1 },
  { id: 2, name: 'mobile-team', hasMember: () => false },
] as unknown as Team[];
const projects = [
  { id: 1, name: 'backend', team_id: 1 },
  { id: 2, name: 'mobile', team_id: 2 },
] as unknown as Project[];

vi.mock('@/utils/mobx', () => ({
  useQuery: (Model: unknown) => [{ items: Model === Project ? projects : teams, shadowLoad: vi.fn() }],
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false, user: { id: 1 } } }));
vi.mock('@/services/http', () => ({
  default: {
    get: vi.fn(async (url: string) => ({ data: url.includes('/files/') ? { entries: [] } : [] })),
  },
  API_BASE: 'http://api.test',
}));

import ProjectsPage from './projects';

async function open(path: string) {
  document.body.innerHTML = '';
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  let url = '';
  const Where = () => {
    const l = useLocation();
    url = l.pathname + l.search;
    return null;
  };
  await act(async () => {
    root.render(
      <MemoryRouter initialEntries={[path]}>
        <Where />
        <Routes>
          <Route path="config/projects/:id?/:tab?" element={<ProjectsPage />} />
        </Routes>
      </MemoryRouter>,
    );
  });
  const click = (el: Element | null | undefined) => act(async () => (el as HTMLElement).click());
  const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.textContent === label);
  return { container, root, click, button, url: () => url };
}

describe('ProjectsPage', () => {
  beforeEach(() => vi.clearAllMocks());

  it('проект и вкладка — в адресе; активный проект шапки (?project=) не теряется', async () => {
    const page = await open('/config/projects?project=2');
    expect(page.container.textContent).toContain('projects.selectProject');
    await page.click(page.container.querySelector('[data-testid="project-row-1"]'));
    expect(page.url()).toBe('/config/projects/1?project=2');
    await page.click(page.button('projects.env'));
    expect(page.url()).toBe('/config/projects/1/env?project=2');
    await page.click(page.container.querySelector('[data-testid="project-row-2"]'));
    expect(page.url()).toBe('/config/projects/2/env?project=2');
    act(() => page.root.unmount());
  });

  it('по ссылке открывается сразу нужная вкладка; переменные правит член команды проекта', async () => {
    const own = await open('/config/projects/1/env');
    expect(own.button('projects.setVariable')).toBeDefined();
    expect(own.button('projects.setSecret')).toBeUndefined();
    act(() => own.root.unmount());
    const foreign = await open('/config/projects/2/env');
    expect(foreign.container.querySelector('[data-testid="project-env-2"]')).not.toBeNull();
    expect(foreign.button('projects.setVariable')).toBeUndefined();
    act(() => foreign.root.unmount());
  });

  it('ссылка на несуществующий проект — так и сказано', async () => {
    const page = await open('/config/projects/99');
    expect(page.container.textContent).toContain('projects.noSuchProject');
    act(() => page.root.unmount());
  });
});
