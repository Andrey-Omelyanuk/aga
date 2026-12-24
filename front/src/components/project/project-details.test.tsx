import { describe, expect, it, vi, beforeEach } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), delete: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectDetails, type ProjectTab } from './ProjectDetails';
import { Project, Team } from '@/models/project';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const URL = 'git@github.com:acme/app.git';
const branches = {
  default_branch: 'trunk',
  branches: [
    { name: 'trunk', commit: 'abc1234', subject: 'первый коммит', author: 'alice', date: '2026-12-20T10:00:00Z' },
  ],
};

async function render(fields: Partial<Project>, isAdmin: boolean, tab: ProjectTab = 'general') {
  Project.getModelDescriptor().cache.clear();
  Team.getModelDescriptor().cache.clear();
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  const teams = [1, 2].map((id) => new Team({ id, name: `team-${id}`, members: [], projects: [] }));
  const project = new Project({ id: 1, name: 'app', team_id: 1, ...fields });
  const onChanged = vi.fn();
  await act(async () => {
    root.render(
      <ProjectDetails
        project={project}
        teams={teams}
        tab={tab}
        onTab={vi.fn()}
        onChanged={onChanged}
        isAdmin={isAdmin}
        canWrite={isAdmin}
      />,
    );
  });
  return { container, root, onChanged };
}

/** Кнопка с надписью; последняя — та, что в открытом окне подтверждения. */
const button = (label: string) =>
  [...document.querySelectorAll('button')].filter((b) => b.textContent === label).at(-1);
const click = (label: string) => act(async () => button(label)!.click());
const field = <T extends HTMLElement>(label: string) => document.querySelector<T>(`[aria-label="${label}"]`)!;

function type(el: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) {
  const event = el instanceof HTMLSelectElement ? 'change' : 'input';
  act(() => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value')!.set!.call(el, value);
    el.dispatchEvent(new Event(event, { bubbles: true }));
  });
}

beforeEach(() => {
  vi.resetAllMocks();
  document.body.innerHTML = '';
  vi.mocked(http.get).mockResolvedValue({ data: branches });
  vi.mocked(http.post).mockResolvedValue({ data: {} });
  vi.mocked(http.patch).mockResolvedValue({ data: {} });
});

describe('Основное', () => {
  it('админ переименовывает проект', async () => {
    const { root, onChanged } = await render({}, true);
    expect(button('projects.rename')!.disabled).toBe(true);
    type(field<HTMLInputElement>('projects.name'), 'app-2');
    await click('projects.rename');
    expect(http.patch).toHaveBeenCalledWith('/projects/1', { name: 'app-2' });
    expect(onChanged).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it('смена команды — только после подтверждения', async () => {
    const { root } = await render({}, true);
    type(field<HTMLSelectElement>('projects.team'), '2');
    expect(http.post).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain('projects.teamConfirm');
    await click('common.cancel');
    expect(http.post).not.toHaveBeenCalled();
    type(field<HTMLSelectElement>('projects.team'), '2');
    await click('projects.teamConfirmAction');
    expect(http.post).toHaveBeenCalledWith('/projects/1/team', { team_id: 2 });
    act(() => root.unmount());
  });

  it('заморозка — после подтверждения, разморозка — сразу', async () => {
    const live = await render({}, true);
    await click('projects.freeze');
    expect(http.post).not.toHaveBeenCalled();
    await click('projects.freeze');
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: true });
    act(() => live.root.unmount());

    const frozen = await render({ frozen: true }, true);
    expect(frozen.container.textContent).toContain('projects.frozen');
    expect(field('projects.name')).toBeNull();
    await click('projects.unfreeze');
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: false });
    act(() => frozen.root.unmount());
  });

  it('участник только смотрит; удаления проекта нет ни у кого', async () => {
    const { container, root } = await render({}, false);
    expect(container.textContent).toContain('team-1');
    expect(container.querySelector('input, select')).toBeNull();
    expect(button('projects.freeze')).toBeUndefined();
    act(() => root.unmount());
    const admin = await render({}, true);
    expect(button('common.delete')).toBeUndefined();
    act(() => admin.root.unmount());
  });
});

describe('Git', () => {
  it('без git: админ заводит его, участник видит, что его нет', async () => {
    const admin = await render({ has_git: false }, true, 'git');
    expect(admin.container.textContent).toContain('projects.noGit');
    await click('projects.createGit');
    expect(http.post).toHaveBeenCalledWith('/projects/1/git', {});
    expect(admin.onChanged).toHaveBeenCalled();
    act(() => admin.root.unmount());

    const participant = await render({ has_git: false, external_url: URL }, false, 'git');
    expect(participant.container.querySelector('input, textarea')).toBeNull();
    for (const label of ['projects.createGit', 'projects.push', 'projects.pull']) {
      expect(button(label)).toBeUndefined();
    }
    act(() => participant.root.unmount());
  });

  it('видны путь в ядре и ветки с последним коммитом', async () => {
    const { container, root } = await render({ has_git: true, git_path: '/git/1.git' }, false, 'git');
    expect(container.textContent).toContain('/git/1.git');
    const branch = container.querySelector('[data-testid="project-branch"]')!;
    for (const part of ['trunk', 'abc1234', 'первый коммит', 'alice', 'projects.defaultBranch']) {
      expect(branch.textContent).toContain(part);
    }
    act(() => root.unmount());
  });

  it('ветки не прочитались — об этом сказано, а не «веток нет»', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container, root } = await render({ has_git: true, git_path: '/git/1.git' }, false, 'git');
    expect(container.textContent).toContain('projects.branchesError');
    expect(container.textContent).not.toContain('projects.noBranches');
    act(() => root.unmount());
  });

  it('ключ вводится многострочно и скрыто, уходит с переносами строк', async () => {
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: URL, has_external_key: true } });
    const { root } = await render({ has_git: true }, true, 'git');
    const key = field<HTMLTextAreaElement>('projects.externalKey');
    expect(key.tagName).toBe('TEXTAREA');
    type(field<HTMLInputElement>('projects.externalUrl'), URL);
    type(key, 'BEGIN\nabc\nEND\n');
    await click('common.save');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: URL, key: 'BEGIN\nabc\nEND\n' });
    expect(key.value).toBe('');
    act(() => root.unmount());
  });

  it('виден только признак ключа; ключ убирается после подтверждения', async () => {
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: URL, has_external_key: false } });
    const { container, root } = await render({ external_url: URL, has_external_key: true }, true, 'git');
    expect(container.textContent).toContain('projects.keySet');
    expect(field<HTMLTextAreaElement>('projects.externalKey').value).toBe('');
    await click('projects.removeKey');
    expect(http.patch).not.toHaveBeenCalled();
    await click('common.delete');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: URL, key: '' });
    expect(toaster.show).toHaveBeenCalledTimes(1);
    act(() => root.unmount());
  });

  it('ядро сбросило ключ из-за другого сервера — админ об этом узнаёт', async () => {
    const other = 'https://example.com/app.git';
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: other, has_external_key: false } });
    const { root } = await render({ external_url: URL, has_external_key: true }, true, 'git');
    type(field<HTMLInputElement>('projects.externalUrl'), other);
    await click('common.save');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: other });
    expect(toaster.show).toHaveBeenCalledWith({ message: 'projects.keyDropped', intent: 'primary' });
    act(() => root.unmount());
  });

  it('отправка и подтягивание — по ветке по умолчанию; причину отказа видно', async () => {
    const { root } = await render({ has_git: true, git_path: '/git/1.git', external_url: URL }, true, 'git');
    await click('projects.push');
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/push', { branch: 'trunk' });
    vi.mocked(http.post).mockRejectedValue({ response: { status: 409, data: 'ветка разошлась\n' } });
    type(field<HTMLInputElement>('projects.branch'), 'dev');
    await click('projects.pull');
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/pull', { branch: 'dev' });
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.pullError: ветка разошлась',
      intent: 'danger',
    });
    act(() => root.unmount());
  });

  it('у замороженного проекта из действий git — только отправка во внешний', async () => {
    const { root } = await render(
      { frozen: true, has_git: true, git_path: '/git/1.git', external_url: URL, has_external_key: true },
      true,
      'git',
    );
    expect(field('projects.externalUrl')).toBeNull();
    expect(button('projects.removeKey')).toBeUndefined();
    expect(button('projects.pull')).toBeUndefined();
    expect(button('projects.push')).toBeDefined();
    act(() => root.unmount());
  });
});

describe('Публикации', () => {
  const apps = [
    { name: 'shop-demo', url: 'http://shop-demo.app.localhost', workstation_id: 1, port: 3001, responds: true },
    { name: 'shop-old', url: 'http://shop-old.app.localhost', workstation_id: 2, port: 3000, responds: false },
  ];

  it('любой участник видит публикации проекта со ссылками', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container, root } = await render({}, false, 'apps');
    expect(http.get).toHaveBeenCalledWith('/projects/1/apps');
    const links = [...container.querySelectorAll<HTMLAnchorElement>('[data-testid="project-app"] a')];
    expect(links.map((a) => a.getAttribute('href'))).toEqual(apps.map((a) => a.url));
    act(() => root.unmount());
  });

  it('видно, какие публикации не отвечают', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container, root } = await render({}, false, 'apps');
    const [live, silent] = [...container.querySelectorAll('[data-testid="project-app"]')];
    expect(live.textContent).not.toContain('projects.appSilent');
    expect(silent.textContent).toContain('projects.appSilent');
    act(() => root.unmount());
  });

  it('сбой загрузки не выглядит как «публикаций нет»', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container, root } = await render({}, false, 'apps');
    expect(container.textContent).toContain('projects.appsError');
    expect(container.textContent).not.toContain('projects.appsEmpty');
    act(() => root.unmount());
  });
});

describe('История', () => {
  it('кто, что и когда изменил', async () => {
    vi.mocked(http.get).mockResolvedValue({
      data: [
        { id: 2, action: 'secret_set', detail: 'TOKEN', actor_id: 2, actor_name: 'bob', created_at: '2026-12-20T10:00:00Z' },
        { id: 1, action: 'created', detail: '', actor_id: 1, actor_name: 'alice', created_at: '2026-12-19T10:00:00Z' },
      ],
    });
    const { container, root } = await render({}, false, 'history');
    const entries = [...container.querySelectorAll('[data-testid="project-history-entry"]')].map((e) => e.textContent);
    expect(entries[0]).toContain('@bob: projects.log.secretSet TOKEN');
    expect(entries[1]).toContain('@alice: projects.log.created');
    act(() => root.unmount());
  });

  it('сбой загрузки не выдаётся за пустую историю', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container, root } = await render({}, false, 'history');
    expect(container.textContent).toContain('projects.historyError');
    expect(container.textContent).not.toContain('history.noChangesYet');
    act(() => root.unmount());
  });
});
