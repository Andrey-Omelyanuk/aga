import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), delete: vi.fn() },
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectList } from './ProjectList';
import { Project, Team } from '@/models/project';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function project(fields: Partial<Project>): Project {
  return new Project({ id: 1, name: 'app', team_id: 1, ...fields });
}

async function render(projects: Project[], canManageGit: boolean, onChanged = vi.fn()) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  const teams = [new Team({ id: 1, name: 'core', members: [], projects: [] })];
  await act(async () => {
    root.render(
      <ProjectList projects={projects} teams={teams} canManageGit={canManageGit} onChanged={onChanged} />,
    );
  });
  return { container, root };
}

function button(container: HTMLElement, label: string) {
  return Array.from(container.querySelectorAll('button')).find((b) => b.textContent === label);
}

function type(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
  act(() => {
    setter.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

describe('ProjectList: git проекта', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    Project.getModelDescriptor().cache.clear();
    Team.getModelDescriptor().cache.clear();
  });

  it('проект без git-репозитория помечен, админ заводит ему git в ядре', async () => {
    vi.mocked(http.post).mockResolvedValue({ data: {} });
    const onChanged = vi.fn();
    const { container, root } = await render([project({ has_git: false })], true, onChanged);
    expect(container.textContent).toContain('projects.noGit');
    await act(async () => button(container, 'projects.createGit')!.click());
    expect(http.post).toHaveBeenCalledWith('/projects/1/git', {});
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('участник не заводит проекту git-репозиторий и не правит внешний репозиторий', async () => {
    const { container, root } = await render(
      [project({ has_git: false, external_url: 'git@github.com:acme/app.git' })],
      false,
    );
    expect(button(container, 'projects.createGit')).toBeUndefined();
    expect(container.querySelector('input')).toBeNull();
    expect(button(container, 'projects.push')).toBeUndefined();
    expect(button(container, 'projects.pull')).toBeUndefined();
    act(() => root.unmount());
  });

  it('у проекта с git виден путь репозитория в ядре', async () => {
    const { container, root } = await render([project({ has_git: true, git_path: '/git/1.git' })], false);
    expect(container.textContent).toContain('/git/1.git');
    expect(container.textContent).not.toContain('projects.noGit');
    act(() => root.unmount());
  });

  it('ключ внешнего репозитория не показывается — виден только признак, что он задан', async () => {
    const { container, root } = await render(
      [project({ has_git: true, external_url: 'https://example.com/app.git', has_external_key: true })],
      true,
    );
    expect(container.textContent).toContain('https://example.com/app.git');
    expect(container.textContent).toContain('projects.keySet');
    const key = container.querySelector('input[type="password"]') as HTMLInputElement;
    expect(key.value).toBe('');
    act(() => root.unmount());
  });

  it('админ задаёт адрес внешнего репозитория и ключ к нему', async () => {
    vi.mocked(http.patch).mockResolvedValue({ data: {} });
    const { container, root } = await render([project({ has_git: true })], true);
    type(container.querySelector('input[aria-label="projects.externalUrl"]') as HTMLInputElement, 'git@github.com:acme/app.git');
    type(container.querySelector('input[type="password"]') as HTMLInputElement, 'KEY');
    await act(async () => button(container, 'common.save')!.click());
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', {
      url: 'git@github.com:acme/app.git',
      key: 'KEY',
    });
    act(() => root.unmount());
  });

  it('админ отправляет ветку во внешний репозиторий и подтягивает её оттуда', async () => {
    vi.mocked(http.post).mockResolvedValue({ data: {} });
    const { container, root } = await render(
      [project({ has_git: true, git_path: '/git/1.git', external_url: 'git@github.com:acme/app.git' })],
      true,
    );
    await act(async () => button(container, 'projects.push')!.click());
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/push', { branch: 'main' });
    await act(async () => button(container, 'projects.pull')!.click());
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/pull', { branch: 'main' });
    act(() => root.unmount());
  });

  it('причину отказа внешнего репозитория админ видит', async () => {
    vi.mocked(http.post).mockRejectedValue({ response: { status: 409, data: 'ветка main разошлась\n' } });
    const { container, root } = await render(
      [project({ has_git: true, git_path: '/git/1.git', external_url: 'git@github.com:acme/app.git' })],
      true,
    );
    await act(async () => button(container, 'projects.pull')!.click());
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.pullError: ветка main разошлась',
      intent: 'danger',
    });
    act(() => root.unmount());
  });

  it('замороженный проект помечен в списке проектов', async () => {
    const { container, root } = await render([project({ frozen: true })], false);
    expect(container.querySelector('[data-testid="project-1"]')?.textContent).toContain('projects.frozen');
    act(() => root.unmount());
  });

  it('админ замораживает и размораживает проект; участнику кнопки нет; удаления нет ни у кого', async () => {
    vi.mocked(http.post).mockResolvedValue({ data: {} });
    const { container, root } = await render([project({})], true);
    expect([...container.querySelectorAll('button')].some((b) => /удал|delete/i.test(b.textContent ?? ''))).toBe(false);
    await act(async () => button(container, 'projects.freeze')!.click());
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: true });
    act(() => root.unmount());
    Project.getModelDescriptor().cache.clear();
    Team.getModelDescriptor().cache.clear();
    const frozen = await render([project({ frozen: true })], true);
    await act(async () => button(frozen.container, 'projects.unfreeze')!.click());
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: false });
    act(() => frozen.root.unmount());
    Project.getModelDescriptor().cache.clear();
    Team.getModelDescriptor().cache.clear();
    const participant = await render([project({})], false);
    expect(button(participant.container, 'projects.freeze')).toBeUndefined();
    act(() => participant.root.unmount());
  });

  it('у замороженного проекта нет правки: git, внешний адрес, подтягивание; отправка во внешний — есть', async () => {
    const { container, root } = await render(
      [project({ frozen: true, has_git: true, git_path: '/git/1.git', external_url: 'git@github.com:acme/app.git' })],
      true,
    );
    expect(container.querySelector('input[aria-label="projects.externalUrl"]')).toBeNull();
    expect(button(container, 'projects.pull')).toBeUndefined();
    expect(button(container, 'projects.push')).toBeDefined();
    act(() => root.unmount());
  });
});
