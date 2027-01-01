import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { TeamList } from './TeamList';
import { TeamEditor } from './TeamEditor';
import { Team, type TeamHistoryEntry } from '@/models/project';
import { User } from '@/models/core';
import http from '@/services/http';
import { render, renderLoaded, type } from '@/test/render';

vi.mock('@/services/http', () => ({
  default: {
    post: vi.fn(async () => ({ data: {} })),
    patch: vi.fn(async () => ({ data: {} })),
    delete: vi.fn(async () => ({ data: {} })),
  },
}));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

beforeEach(() => {
  vi.clearAllMocks();
});

// Модели mobx-model-ui кэшируются по id — каждой команде теста свой id.
let nextId = 1;

const team = () =>
  new Team({
    id: nextId++,
    name: 'core',
    members: [
      { user_id: 3, name: 'bob', kind: 'human' },
      { user_id: 2, name: 'alice', kind: 'human' },
      { user_id: 4, name: 'coder', kind: 'bot' },
    ],
    projects: [
      { id: 1, name: 'backend' },
      { id: 2, name: 'mobile' },
    ],
  });

const teamUi = () =>
  new Team({
    id: nextId++,
    name: 'ui',
    members: [
      { user_id: 2, name: 'alice', kind: 'human' },
      { user_id: 6, name: 'carol', kind: 'human' },
    ],
    projects: [{ id: 3, name: 'mobx-model-ui' }],
  });

const teamRows = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('[data-testid="team"]'));

const users = [
  { id: 2, name: 'alice', kind: 'human' },
  { id: 3, name: 'bob', kind: 'human' },
  { id: 4, name: 'coder', kind: 'bot' },
  { id: 6, name: 'carol', kind: 'human' },
].map((u) => new User(u));

const history: TeamHistoryEntry[] = [
  { id: 1, action: 'added', user_id: 3, user_name: 'bob', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:00:00Z' },
  { id: 2, action: 'added', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:01:00Z' },
  { id: 3, action: 'removed', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-06T10:30:00Z' },
  { id: 4, action: 'added', user_id: 6, user_name: 'carol', actor_id: 9, actor_name: 'root-bot', asked_by_name: 'bob', created_at: '2026-12-07T10:30:00Z' },
];

async function renderEditor(canManage: boolean, onChanged = () => {}) {
  const teamModel = team();
  const { container } = await renderLoaded(
    <TeamEditor
      team={teamModel}
      users={users}
      canManage={canManage}
      onChanged={onChanged}
      loadHistory={async () => history}
    />,
  );
  return { container, team: teamModel };
}

describe('teams page', () => {
  it('shows only team names in the list — no members or projects in the row', () => {
    const { container } = render(
      <TeamList
        teams={[team(), teamUi()]}
        selectedId={null}
        onSelect={() => {}}
        onChanged={() => {}}
        canCreate
      />,
    );
    const rows = teamRows(container);
    expect(rows.length).toBe(2);
    expect(rows[0].textContent).toContain('core');
    expect(rows[1].textContent).toContain('ui');
    const text = container.textContent ?? '';
    expect(text).not.toContain('@alice');
    expect(text).not.toContain('@coder');
    expect(text).not.toContain('backend');
    expect(text).not.toContain('mobile');
  });

  it('searches teams by member and by project, and selects a team', () => {
    const onSelect = vi.fn();
    const { container } = render(
      <TeamList
        teams={[team(), teamUi()]}
        selectedId={null}
        onSelect={onSelect}
        onChanged={() => {}}
        canCreate={false}
      />,
    );
    const input = container.querySelector<HTMLInputElement>(
      'input[placeholder="teams.searchPlaceholder"]',
    )!;
    // Поиск по участнику: coder есть только в core.
    type(input, 'coder');
    expect(teamRows(container).length).toBe(1);
    expect(teamRows(container)[0].textContent).toContain('core');

    // Поиск по проекту: mobx-model-ui есть только в ui.
    type(input, 'mobx-model-ui');
    expect(teamRows(container).length).toBe(1);
    expect(teamRows(container)[0].textContent).toContain('ui');

    // Клик по строке выбирает команду.
    act(() => (teamRows(container)[0] as HTMLButtonElement).click());
    expect(onSelect).toHaveBeenCalled();

    // Ничего не найдено — подсказка, а не пустой список.
    type(input, 'no-such-team');
    expect(teamRows(container).length).toBe(0);
    expect(container.textContent).toContain('teams.notFound');

    // Очистка поиска возвращает все команды.
    type(input, '');
    expect(teamRows(container).length).toBe(2);
  });

  it('участник не создаёт команду: форма создания только у админа', () => {
    const asParticipant = render(
      <TeamList teams={[team()]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate={false} />,
    );
    expect(asParticipant.container.querySelector('input[placeholder="teams.newName"]')).toBeNull();
    expect(asParticipant.container.textContent).not.toContain('teams.create');
    // Поиск доступен и участнику.
    expect(
      asParticipant.container.querySelector('input[placeholder="teams.searchPlaceholder"]'),
    ).not.toBeNull();

    const asAdmin = render(
      <TeamList teams={[]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate />,
    );
    expect(asAdmin.container.querySelector('input[placeholder="teams.newName"]')).not.toBeNull();
    expect(asAdmin.container.textContent).toContain('teams.create');
  });

  it('у членов команды нет ролей, есть только членство', async () => {
    const { container } = await renderEditor(true);
    // В строке члена — только имя (у бота со значком) и «убрать», единственный
    // выбор — кого добавить.
    const members = [...container.querySelectorAll('[data-testid="team-member"]')];
    expect(members.map((m) => m.textContent)).toEqual([
      '@bobteams.removeMember',
      '@aliceteams.removeMember',
      '@coderusers.botteams.removeMember',
    ]);
    expect(container.querySelectorAll('select').length).toBe(1);
  });

  it('админ добавляет и убирает членов; участник не меняет состав команды, даже своей', async () => {
    const admin = await renderEditor(true);
    const candidates = Array.from(
      admin.container.querySelectorAll('select[aria-label="teams.newMember"] option'),
    ).map((o) => o.textContent);
    // Кандидаты — только не члены.
    expect(candidates).toEqual(['teams.newMember', '@carol']);
    expect(admin.container.textContent).toContain('teams.removeMember');

    const participant = await renderEditor(false);
    expect(participant.container.querySelector('select')).toBeNull();
    expect(participant.container.textContent).not.toContain('teams.removeMember');
    expect(participant.container.textContent).not.toContain('teams.addMember');
    expect(participant.container.textContent).toContain('@alice');
  });

  it('админ меняет название команды в деталях, участник — только видит', async () => {
    const onChanged = vi.fn();
    const admin = await renderEditor(true, onChanged);
    const input = admin.container.querySelector<HTMLInputElement>('input[aria-label="teams.name"]')!;
    expect(input.value).toBe('core');
    type(input, 'renamed');
    const save = [...admin.container.querySelectorAll('button')].find(
      (b) => b.textContent === 'teams.saveName',
    ) as HTMLButtonElement;
    expect(save.disabled).toBe(false);
    await act(async () => save.click());
    expect(http.patch).toHaveBeenCalledWith(`/teams/${admin.team.id}`, { name: 'renamed' });
    expect(onChanged).toHaveBeenCalled();

    const participant = await renderEditor(false);
    expect(participant.container.querySelector('input[aria-label="teams.name"]')).toBeNull();
    expect(participant.container.querySelector('h1')?.textContent).toBe('core');
  });

  it('в истории команды видно, кто, когда и кого в неё добавил', async () => {
    const { container } = await renderEditor(false);
    const entries = Array.from(container.querySelectorAll('[data-testid="team-history-entry"]'));
    expect(entries.length).toBe(4);
    const added = entries[1].textContent ?? '';
    expect(added).toContain('@bob teams.historyAdded @carol');
    expect(added).toContain(new Date('2026-12-05T09:01:00Z').toLocaleString('ru'));
  });

  it('в истории команды видно, кто, когда и кого из неё убрал', async () => {
    const { container } = await renderEditor(false);
    const entries = Array.from(container.querySelectorAll('[data-testid="team-history-entry"]'));
    const removed = entries[2].textContent ?? '';
    expect(removed).toContain('@bob teams.historyRemoved @carol');
    expect(removed).toContain(new Date('2026-12-06T10:30:00Z').toLocaleString('ru'));
  });

  it('в истории команды видно, по чьей просьбе её изменил суперадмин', async () => {
    const { container } = await renderEditor(false);
    const entries = [...container.querySelectorAll('[data-testid="team-history-entry"]')];
    expect(entries[3].textContent).toContain('@root-bot history.askedBy @bob teams.historyAdded @carol');
    expect(entries[2].textContent).not.toContain('history.askedBy');
  });
});
