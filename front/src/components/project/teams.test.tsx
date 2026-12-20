import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { TeamList } from './TeamList';
import { TeamEditor } from './TeamEditor';
import { Team, type TeamHistoryEntry } from '@/models/project';
import { User } from '@/models/core';
import http from '@/services/http';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

function team(name = 'core'): Team {
  const t = new Team();
  t.id = nextId++;
  t.name = name;
  t.members = [
    { user_id: 3, name: 'bob', kind: 'human' },
    { user_id: 2, name: 'alice', kind: 'human' },
    { user_id: 4, name: 'coder', kind: 'bot' },
  ];
  t.projects = [
    { id: 1, name: 'backend' },
    { id: 2, name: 'mobile' },
  ];
  return t;
}

function teamUi(): Team {
  const t = team('ui');
  t.members = [
    { user_id: 2, name: 'alice', kind: 'human' },
    { user_id: 6, name: 'carol', kind: 'human' },
  ];
  t.projects = [{ id: 3, name: 'mobx-model-ui' }];
  return t;
}

function setInput(input: HTMLInputElement, value: string) {
  act(() => {
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
    setter.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const teamRows = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('[data-testid="team"]'));

function user(id: number, name: string, kind = 'human'): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = kind;
  return u;
}

const users = [user(2, 'alice'), user(3, 'bob'), user(4, 'coder', 'bot'), user(6, 'carol')];

const history: TeamHistoryEntry[] = [
  { id: 1, action: 'added', user_id: 3, user_name: 'bob', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:00:00Z' },
  { id: 2, action: 'added', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:01:00Z' },
  { id: 3, action: 'removed', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-06T10:30:00Z' },
];

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(node));
  return { container, root };
}

async function renderEditor(canManage: boolean, onChanged = () => {}) {
  const teamModel = team();
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  await act(async () => {
    root.render(
      <TeamEditor
        team={teamModel}
        users={users}
        canManage={canManage}
        onChanged={onChanged}
        loadHistory={async () => history}
      />,
    );
  });
  return { container, root, team: teamModel };
}

describe('teams page', () => {
  it('shows only team names in the list — no members or projects in the row', () => {
    const { container, root } = render(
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
    act(() => root.unmount());
  });

  it('searches teams by member and by project, and selects a team', () => {
    const onSelect = vi.fn();
    const { container, root } = render(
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
    setInput(input, 'coder');
    expect(teamRows(container).length).toBe(1);
    expect(teamRows(container)[0].textContent).toContain('core');

    // Поиск по проекту: mobx-model-ui есть только в ui.
    setInput(input, 'mobx-model-ui');
    expect(teamRows(container).length).toBe(1);
    expect(teamRows(container)[0].textContent).toContain('ui');

    // Клик по строке выбирает команду.
    act(() => (teamRows(container)[0] as HTMLButtonElement).click());
    expect(onSelect).toHaveBeenCalled();

    // Ничего не найдено — подсказка, а не пустой список.
    setInput(input, 'no-such-team');
    expect(teamRows(container).length).toBe(0);
    expect(container.textContent).toContain('teams.notFound');

    // Очистка поиска возвращает все команды.
    setInput(input, '');
    expect(teamRows(container).length).toBe(2);
    act(() => root.unmount());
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
    act(() => asParticipant.root.unmount());

    const asAdmin = render(
      <TeamList teams={[]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate />,
    );
    expect(asAdmin.container.querySelector('input[placeholder="teams.newName"]')).not.toBeNull();
    expect(asAdmin.container.textContent).toContain('teams.create');
    act(() => asAdmin.root.unmount());
  });

  it('у членов команды нет ролей, есть только членство', async () => {
    const list = render(
      <TeamList teams={[team()]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate />,
    );
    expect(list.container.textContent).not.toContain('teams.role');
    act(() => list.root.unmount());
    const editor = await renderEditor(true);
    // Ни показа роли, ни выбора роли — ни у членов, ни у нового.
    expect(editor.container.textContent).not.toContain('teams.role');
    expect(editor.container.querySelectorAll('select').length).toBe(1);
    expect(editor.container.querySelectorAll('[data-testid="team-member"]').length).toBe(3);
    act(() => editor.root.unmount());
  });

  it('админ добавляет и убирает членов; участник не меняет состав команды, даже своей', async () => {
    const admin = await renderEditor(true);
    const candidates = Array.from(
      admin.container.querySelectorAll('select[aria-label="teams.newMember"] option'),
    ).map((o) => o.textContent);
    // Кандидаты — только не члены.
    expect(candidates).toEqual(['teams.newMember', '@carol']);
    expect(admin.container.textContent).toContain('teams.removeMember');
    act(() => admin.root.unmount());

    const participant = await renderEditor(false);
    expect(participant.container.querySelector('select')).toBeNull();
    expect(participant.container.textContent).not.toContain('teams.removeMember');
    expect(participant.container.textContent).not.toContain('teams.addMember');
    expect(participant.container.textContent).toContain('@alice');
    act(() => participant.root.unmount());
  });

  it('админ меняет название команды в деталях, участник — только видит', async () => {
    const onChanged = vi.fn();
    const admin = await renderEditor(true, onChanged);
    const input = admin.container.querySelector<HTMLInputElement>('input[aria-label="teams.name"]')!;
    expect(input.value).toBe('core');
    setInput(input, 'renamed');
    const save = [...admin.container.querySelectorAll('button')].find(
      (b) => b.textContent === 'teams.saveName',
    ) as HTMLButtonElement;
    expect(save.disabled).toBe(false);
    await act(async () => save.click());
    expect(http.patch).toHaveBeenCalledWith(`/teams/${admin.team.id}`, { name: 'renamed' });
    expect(onChanged).toHaveBeenCalled();
    act(() => admin.root.unmount());

    const participant = await renderEditor(false);
    expect(participant.container.querySelector('input[aria-label="teams.name"]')).toBeNull();
    expect(participant.container.querySelector('h1')?.textContent).toBe('core');
    act(() => participant.root.unmount());
  });

  it('в истории команды видно, кто, когда и кого в неё добавил', async () => {
    const { container, root } = await renderEditor(false);
    const entries = Array.from(container.querySelectorAll('[data-testid="team-history-entry"]'));
    expect(entries.length).toBe(3);
    const added = entries[1].textContent ?? '';
    expect(added).toContain('@bob teams.historyAdded @carol');
    expect(added).toContain(new Date('2026-12-05T09:01:00Z').toLocaleString());
    act(() => root.unmount());
  });

  it('в истории команды видно, кто, когда и кого из неё убрал', async () => {
    const { container, root } = await renderEditor(false);
    const entries = Array.from(container.querySelectorAll('[data-testid="team-history-entry"]'));
    const removed = entries[2].textContent ?? '';
    expect(removed).toContain('@bob teams.historyRemoved @carol');
    expect(removed).toContain(new Date('2026-12-06T10:30:00Z').toLocaleString());
    act(() => root.unmount());
  });
});
