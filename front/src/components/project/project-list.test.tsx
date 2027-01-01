import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), delete: vi.fn() },
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectList } from './ProjectList';
import { Project, Team } from '@/models/project';
import { button, press, renderLoaded, type } from '@/test/render';

const team = (id: number, name: string) => new Team({ id, name, members: [], projects: [] });
let projects: Project[];
let teams: Team[];

async function render(createTeams: Team[]) {
  const onSelect = vi.fn();
  const onCreated = vi.fn();
  const { container } = await renderLoaded(
    <ProjectList
      projects={projects}
      teams={teams}
      createTeams={createTeams}
      selectedId={1}
      onSelect={onSelect}
      onCreated={onCreated}
    />,
  );
  return { container, onSelect, onCreated };
}

const rows = (c: HTMLElement) =>
  [...c.querySelectorAll<HTMLButtonElement>('[data-testid^="project-row-"]')].map((r) => r.dataset.testid);
describe('ProjectList', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    Project.getModelDescriptor().cache.clear();
    Team.getModelDescriptor().cache.clear();
    teams = [team(1, 'core'), team(2, 'mobile-team')];
    projects = [
      new Project({ id: 1, name: 'backend', team_ids: [1] }),
      new Project({ id: 2, name: 'app', team_ids: [2], frozen: true }),
    ];
  });

  it('у проекта настроек вместо команд сказано, что это за проект', async () => {
    projects = [new Project({ id: 9, name: 'settings', team_ids: [], is_settings: true })];
    const { container } = await render(teams);
    const row = container.querySelector('[data-testid="project-row-9"]')!;
    expect(row.textContent).toContain('projects.settings');
  });

  it('в строке — имя, команда и метка заморозки; клик выбирает проект', async () => {
    const { container, onSelect } = await render(teams);
    const app = container.querySelector<HTMLButtonElement>('[data-testid="project-row-2"]')!;
    expect(app.textContent).toBe('appmobile-teamprojects.frozen');
    expect(container.querySelector('[data-testid="project-row-1"]')!.getAttribute('aria-current')).toBe('true');
    act(() => app.click());
    expect(onSelect).toHaveBeenCalledWith(2);
  });

  it('поиск — по имени проекта и команды; пустой результат — не «проектов нет»', async () => {
    const { container } = await render(teams);
    const search = container.querySelector<HTMLInputElement>('input[aria-label="projects.searchPlaceholder"]')!;
    type(search, 'BACK');
    expect(rows(container)).toEqual(['project-row-1']);
    type(search, 'mobile');
    expect(rows(container)).toEqual(['project-row-2']);
    type(search, 'нет такого');
    expect(container.textContent).toContain('projects.notFound');
    expect(container.textContent).not.toContain('projects.empty');
  });

  it('участник без команд проект не создаёт — видит, что делать', async () => {
    const { container } = await render([]);
    expect(button(container, 'projects.addProject')).toBeUndefined();
    expect(container.textContent).toContain('projects.noTeamToCreate');
  });

  it('единственная команда подставляется сама; созданный проект открывается', async () => {
    vi.mocked(http.post).mockResolvedValue({ data: { id: 7 } });
    const { container, onCreated } = await render([teams[0]]);
    expect(container.querySelector('select')).toBeNull();
    type(container.querySelector<HTMLInputElement>('input[aria-label="projects.namePlaceholder"]')!, ' new ');
    await press(container, 'projects.addProject');
    expect(http.post).toHaveBeenCalledWith('/projects', { name: 'new', team_id: 1 });
    expect(onCreated).toHaveBeenCalledWith(7);
  });

  it('команд несколько — без выбора не создать; причину отказа видно, имя остаётся в поле', async () => {
    vi.mocked(http.post).mockRejectedValue({ response: { status: 409, data: 'имя «app» уже занято' } });
    const { container, onCreated } = await render(teams);
    const name = container.querySelector<HTMLInputElement>('input[aria-label="projects.namePlaceholder"]')!;
    type(name, 'app');
    expect(button(container, 'projects.addProject')!.disabled).toBe(true);
    type(container.querySelector('select')!, '2');
    await press(container, 'projects.addProject');
    expect(http.post).toHaveBeenCalledWith('/projects', { name: 'app', team_id: 2 });
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.addError: имя «app» уже занято',
      intent: 'danger',
    });
    expect(onCreated).not.toHaveBeenCalled();
    expect(name.value).toBe('app');
  });
});
