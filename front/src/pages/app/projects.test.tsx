import { beforeEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router-dom';
import { Project, Team } from '@/models/project';

const teams = [
  { id: 1, name: 'core', hasMember: (id?: number) => id === 1 },
  { id: 2, name: 'mobile-team', hasMember: () => false },
] as unknown as Team[];
const projects = [
  { id: 1, name: 'backend', team_ids: [1] },
  { id: 2, name: 'mobile', team_ids: [2] },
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
import { button, click, press, renderLoaded } from '@/test/render';

async function open(path: string) {
  let url = '';
  const Where = () => {
    const l = useLocation();
    url = l.pathname + l.search;
    return null;
  };
  const { container } = await renderLoaded(
    <MemoryRouter initialEntries={[path]}>
      <Where />
      <Routes>
        <Route path="config/projects/:id?/:tab?" element={<ProjectsPage />} />
      </Routes>
    </MemoryRouter>,
  );
  return { container, url: () => url };
}

describe('ProjectsPage', () => {
  beforeEach(() => vi.clearAllMocks());

  it('проект и вкладка — в адресе; активный проект шапки (?project=) не теряется', async () => {
    const page = await open('/config/projects?project=2');
    expect(page.container.textContent).toContain('projects.selectProject');
    await click(page.container.querySelector('[data-testid="project-row-1"]')!);
    expect(page.url()).toBe('/config/projects/1?project=2');
    await press(page.container, 'projects.env');
    expect(page.url()).toBe('/config/projects/1/env?project=2');
    await click(page.container.querySelector('[data-testid="project-row-2"]')!);
    expect(page.url()).toBe('/config/projects/2/env?project=2');
  });

  it('по ссылке открывается сразу нужная вкладка; переменные правит член команды проекта', async () => {
    const own = await open('/config/projects/1/env');
    expect(button(own.container, 'projects.setVariable')).toBeDefined();
    expect(button(own.container, 'projects.setSecret')).toBeUndefined();
    const foreign = await open('/config/projects/2/env');
    expect(foreign.container.querySelector('[data-testid="project-env-2"]')).not.toBeNull();
    expect(button(foreign.container, 'projects.setVariable')).toBeUndefined();
  });

  it('ссылка на несуществующий проект — так и сказано', async () => {
    const page = await open('/config/projects/99');
    expect(page.container.textContent).toContain('projects.noSuchProject');
  });
});
