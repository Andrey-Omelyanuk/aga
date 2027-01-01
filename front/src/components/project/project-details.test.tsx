import { describe, expect, it, vi, beforeEach } from 'vitest';

vi.mock('@/services/http', () => ({
  default: { get: vi.fn(), post: vi.fn(), patch: vi.fn(), delete: vi.fn() },
  API_BASE: 'http://api.test',
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

import http from '@/services/http';
import { toaster } from '@/utils/toaster';
import { ProjectDetails, type ProjectTab } from './ProjectDetails';
import { Project, Team } from '@/models/project';
import { button, field, openTechDetails, press, renderLoaded, techDetails, type } from '@/test/render';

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
  const teams = [1, 2].map((id) => new Team({ id, name: `team-${id}`, members: [], projects: [] }));
  const project = new Project({ id: 1, name: 'app', team_ids: [1], ...fields });
  const onChanged = vi.fn();
  const view = await renderLoaded(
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
  return { ...view, onChanged };
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(http.get).mockResolvedValue({ data: branches });
  vi.mocked(http.post).mockResolvedValue({ data: {} });
  vi.mocked(http.patch).mockResolvedValue({ data: {} });
  vi.mocked(http.delete).mockResolvedValue({ data: {} });
});

describe('Проект настроек', () => {
  const settings = { team_ids: [], is_settings: true };
  const tabsOf = (container: HTMLElement) =>
    [...container.querySelector('nav')!.querySelectorAll('button')].map((tab) => tab.textContent);

  it('вместо команд и заморозки сказано, кто его видит', async () => {
    const { container } = await render(settings, true);
    expect(container.textContent).toContain('projects.settingsHint');
    expect(container.textContent).not.toContain('projects.teams');
    expect(button(document, 'projects.freeze')).toBeFalsy();
    expect(button(document, 'projects.rename')).toBeTruthy();
  });

  it('git, переменных и публикаций у него нет, даже по адресу вкладки', async () => {
    const { container } = await render(settings, true, 'env');
    expect(tabsOf(container)).toEqual(['projects.tabGeneral', 'projects.tabFiles', 'projects.tabHistory']);
    expect(container.textContent).toContain('projects.settingsHint');
  });

  it('git, который остался от проекта кластера, админ видит', async () => {
    const { container } = await render({ ...settings, has_git: true }, true);
    expect(tabsOf(container)).toContain('Git');
  });
});

describe('Основное', () => {
  it('админ переименовывает проект', async () => {
    const { onChanged } = await render({}, true);
    expect(button(document, 'projects.rename')!.disabled).toBe(true);
    type(field(document, 'projects.name'), 'app-2');
    await press(document, 'projects.rename');
    expect(http.patch).toHaveBeenCalledWith('/projects/1', { name: 'app-2' });
    expect(onChanged).toHaveBeenCalled();
  });

  it('админ добавляет команду; предлагаются только те, которых у проекта ещё нет', async () => {
    const { onChanged } = await render({}, true);
    const select = field<HTMLSelectElement>(document, 'projects.selectTeam');
    expect([...select.options].map((o) => o.textContent)).toEqual(['projects.selectTeam', 'team-2']);
    type(select, '2');
    await press(document, 'projects.addTeam');
    expect(http.post).toHaveBeenCalledWith('/projects/1/teams', { team_id: 2 });
    expect(onChanged).toHaveBeenCalled();
  });

  it('команда убирается после подтверждения; последнюю убрать нельзя', async () => {
    const two = await render({ team_ids: [1, 2] }, true);
    const rows = two.container.querySelectorAll('[data-testid="project-team"]');
    expect(rows).toHaveLength(2);
    await press(rows[0], 'projects.removeTeam');
    expect(http.delete).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain('projects.teamRemoveMessage');
    await press(document.querySelector('[role="dialog"]')!, 'projects.removeTeam');
    expect(http.delete).toHaveBeenCalledWith('/projects/1/teams/1');
    two.unmount();

    await render({}, true);
    expect(button(document, 'projects.removeTeam')).toBeUndefined();
  });

  it('заморозка — после подтверждения, разморозка — сразу', async () => {
    const live = await render({}, true);
    await press(document, 'projects.freeze');
    expect(http.post).not.toHaveBeenCalled();
    await press(document, 'projects.freeze');
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: true });
    live.unmount();

    const frozen = await render({ frozen: true }, true);
    expect(frozen.container.textContent).toContain('projects.frozen');
    expect(field(document, 'projects.name')).toBeNull();
    await press(document, 'projects.unfreeze');
    expect(http.post).toHaveBeenCalledWith('/projects/1/frozen', { frozen: false });
  });

  it('участник только смотрит; удаления проекта нет ни у кого', async () => {
    const { container, unmount } = await render({}, false);
    expect(container.textContent).toContain('team-1');
    expect(container.querySelector('input, select')).toBeNull();
    expect(button(document, 'projects.freeze')).toBeUndefined();
    unmount();
    await render({}, true);
    expect(button(document, 'common.delete')).toBeUndefined();
  });
});

describe('Git', () => {
  it('без git: админ заводит его, участник видит, что его нет', async () => {
    const admin = await render({ has_git: false }, true, 'git');
    expect(admin.container.textContent).toContain('projects.noGit');
    await press(document, 'projects.createGit');
    expect(http.post).toHaveBeenCalledWith('/projects/1/git', {});
    expect(admin.onChanged).toHaveBeenCalled();
    admin.unmount();

    const participant = await render({ has_git: false, external_url: URL }, false, 'git');
    expect(participant.container.querySelector('input, textarea')).toBeNull();
    for (const label of ['projects.createGit', 'projects.push', 'projects.pull']) {
      expect(button(document, label)).toBeUndefined();
    }
  });

  it('админ видит путь в ядре и ветки с последним коммитом', async () => {
    const { container } = await render({ has_git: true, git_path: '/git/1.git' }, true, 'git');
    expect(container.textContent).toContain('/git/1.git');
    const branch = container.querySelector('[data-testid="project-branch"]')!;
    for (const part of ['trunk', 'abc1234', 'первый коммит', 'alice', 'projects.defaultBranch']) {
      expect(branch.textContent).toContain(part);
    }
  });

  it('на вкладке Git участник видит ветки, раскрыв «Технические детали»', async () => {
    const { container } = await render({ has_git: true, git_path: '/git/1.git' }, false, 'git');
    const details = techDetails(container)!;
    expect(details.open).toBe(false);
    const branch = container.querySelector('[data-testid="project-branch"]')!;
    expect(details.contains(branch)).toBe(true);
    // Путь в ядре — адрес для станций: он там же.
    const visible = container.textContent!.replace(details.textContent!, '');
    expect(visible).not.toContain('/git/1.git');
    expect(visible).not.toContain('trunk');

    await openTechDetails(container);
    expect(details.open).toBe(true);
    expect(branch.textContent).toContain('trunk');
  });

  it('админ видит ветки сразу, ничего не раскрывая', async () => {
    const { container } = await render({ has_git: true, git_path: '/git/1.git' }, true, 'git');
    expect(container.querySelector('[data-testid="project-branch"]')).not.toBeNull();
    expect(techDetails(container)).toBeNull();
  });

  it('ветки не прочитались — об этом сказано, а не «веток нет»', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container } = await render({ has_git: true, git_path: '/git/1.git' }, true, 'git');
    expect(container.textContent).toContain('projects.branchesError');
    expect(container.textContent).not.toContain('projects.noBranches');
  });

  it('ключ вводится многострочно и скрыто, уходит с переносами строк', async () => {
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: URL, has_external_key: true } });
    await render({ has_git: true }, true, 'git');
    const key = field<HTMLTextAreaElement>(document, 'projects.externalKey');
    expect(key.tagName).toBe('TEXTAREA');
    type(field(document, 'projects.externalUrl'), URL);
    type(key, 'BEGIN\nabc\nEND\n');
    await press(document, 'common.save');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: URL, key: 'BEGIN\nabc\nEND\n' });
    expect(key.value).toBe('');
  });

  it('виден только признак ключа; ключ убирается после подтверждения', async () => {
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: URL, has_external_key: false } });
    const { container } = await render({ external_url: URL, has_external_key: true }, true, 'git');
    expect(container.textContent).toContain('projects.keySet');
    expect(field<HTMLTextAreaElement>(document, 'projects.externalKey').value).toBe('');
    await press(document, 'projects.removeKey');
    expect(http.patch).not.toHaveBeenCalled();
    await press(document, 'common.delete');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: URL, key: '' });
    expect(toaster.show).toHaveBeenCalledTimes(1);
  });

  it('ядро сбросило ключ из-за другого сервера — админ об этом узнаёт', async () => {
    const other = 'https://example.com/app.git';
    vi.mocked(http.patch).mockResolvedValue({ data: { external_url: other, has_external_key: false } });
    await render({ external_url: URL, has_external_key: true }, true, 'git');
    type(field(document, 'projects.externalUrl'), other);
    await press(document, 'common.save');
    expect(http.patch).toHaveBeenCalledWith('/projects/1/external', { url: other });
    expect(toaster.show).toHaveBeenCalledWith({ message: 'projects.keyDropped', intent: 'primary' });
  });

  it('отправка и подтягивание — по ветке по умолчанию; причину отказа видно', async () => {
    await render({ has_git: true, git_path: '/git/1.git', external_url: URL }, true, 'git');
    await press(document, 'projects.push');
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/push', { branch: 'trunk' });
    vi.mocked(http.post).mockRejectedValue({ response: { status: 409, data: 'ветка разошлась\n' } });
    type(field(document, 'projects.branch'), 'dev');
    await press(document, 'projects.pull');
    expect(http.post).toHaveBeenCalledWith('/projects/1/external/pull', { branch: 'dev' });
    expect(toaster.show).toHaveBeenCalledWith({
      message: 'projects.pullError: ветка разошлась',
      intent: 'danger',
    });
  });

  it('у замороженного проекта из действий git — только отправка во внешний', async () => {
    await render(
      { frozen: true, has_git: true, git_path: '/git/1.git', external_url: URL, has_external_key: true },
      true,
      'git',
    );
    expect(field(document, 'projects.externalUrl')).toBeNull();
    expect(button(document, 'projects.removeKey')).toBeUndefined();
    expect(button(document, 'projects.pull')).toBeUndefined();
    expect(button(document, 'projects.push')).toBeDefined();
  });
});

describe('Публикации', () => {
  const apps = [
    { name: 'shop-demo', url: 'http://shop-demo.app.localhost', workstation_id: 1, port: 3001, responds: true },
    { name: 'shop-old', url: 'http://shop-old.app.localhost', workstation_id: 2, port: 3000, responds: false },
  ];

  it('любой участник видит публикации проекта со ссылками', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container } = await render({}, false, 'apps');
    expect(http.get).toHaveBeenCalledWith('/projects/1/apps');
    const links = [...container.querySelectorAll<HTMLAnchorElement>('[data-testid="project-app"] a')];
    expect(links.map((a) => a.getAttribute('href'))).toEqual(apps.map((a) => a.url));
  });

  it('видно, какие публикации не отвечают', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container } = await render({}, false, 'apps');
    const [live, silent] = [...container.querySelectorAll('[data-testid="project-app"]')];
    expect(live.textContent).not.toContain('projects.appSilent');
    expect(silent.textContent).toContain('projects.appSilent');
  });

  it('у публикации участник видит ссылку, а станцию и порт — в «Технических деталях»', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container } = await render({}, false, 'apps');
    const row = container.querySelector('[data-testid="project-app"]')!;
    expect(row.textContent).toBe('http://shop-demo.app.localhost');
    const details = techDetails(container)!;
    expect(details.open).toBe(false);
    await openTechDetails(container);
    expect(details.open).toBe(true);
    expect(details.textContent).toContain('shop-demo ws-1:3001');
    expect(details.textContent).toContain('shop-old ws-2:3000');
  });

  it('админ видит станцию и порт публикации сразу, ничего не раскрывая', async () => {
    vi.mocked(http.get).mockResolvedValue({ data: apps });
    const { container } = await render({}, true, 'apps');
    expect(container.querySelector('[data-testid="project-app"]')!.textContent).toContain('ws-1:3001');
    expect(techDetails(container)).toBeNull();
  });

  it('сбой загрузки не выглядит как «публикаций нет»', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container } = await render({}, false, 'apps');
    expect(container.textContent).toContain('projects.appsError');
    expect(container.textContent).not.toContain('projects.appsEmpty');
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
    const { container } = await render({}, false, 'history');
    const entries = [...container.querySelectorAll('[data-testid="project-history-entry"]')].map((e) => e.textContent);
    expect(entries[0]).toContain('@bob: projects.log.secretSet TOKEN');
    expect(entries[1]).toContain('@alice: projects.log.created');
  });

  it('в истории проекта видно, по чьей просьбе его изменил бот-админ', async () => {
    const entry = { actor_id: 9, actor_name: 'root-bot', created_at: '2026-12-20T10:00:00Z' };
    vi.mocked(http.get).mockResolvedValue({
      data: [{ ...entry, id: 1, action: 'renamed', detail: 'shop', asked_by_name: 'bob' }],
    });
    const { container } = await render({}, false, 'history');
    expect(container.textContent).toContain('@root-bot history.askedBy @bob: projects.log.renamed shop');
  });

  it('в истории проекта участник видит публикации без станции и порта', async () => {
    const entry = { actor_id: 1, actor_name: 'ops', created_at: '2026-12-20T10:00:00Z' };
    vi.mocked(http.get).mockResolvedValue({
      data: [
        { ...entry, id: 2, action: 'app_published', detail: 'shop (ws-1:3001)' },
        { ...entry, id: 1, action: 'renamed', detail: 'app (старый)' },
      ],
    });
    const participant = await render({}, false, 'history');
    expect(participant.container.textContent).toContain('projects.log.appPublished shop');
    expect(participant.container.textContent).not.toContain('ws-1');
    // Скобки в других записях — не станция.
    expect(participant.container.textContent).toContain('app (старый)');
    participant.unmount();

    const admin = await render({}, true, 'history');
    expect(admin.container.textContent).toContain('shop (ws-1:3001)');
  });

  it('сбой загрузки не выдаётся за пустую историю', async () => {
    vi.mocked(http.get).mockRejectedValue(new Error('boom'));
    const { container } = await render({}, false, 'history');
    expect(container.textContent).toContain('projects.historyError');
    expect(container.textContent).not.toContain('history.noChangesYet');
  });
});
