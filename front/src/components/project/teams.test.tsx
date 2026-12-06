import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { TeamList } from './TeamList';
import { TeamEditor } from './TeamEditor';
import { Team, type TeamHistoryEntry } from '@/models/project';
import { User } from '@/models/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Модели mobx-model-ui кэшируются по id — каждой команде теста свой id.
let nextId = 1;

function team(): Team {
  const t = new Team();
  t.id = nextId++;
  t.name = 'core';
  t.members = [
    { user_id: 3, name: 'bob', kind: 'human' },
    { user_id: 2, name: 'alice', kind: 'human' },
    { user_id: 4, name: 'coder', kind: 'bot' },
  ];
  t.projects = [
    { id: 1, git_url: 'https://example.com/backend.git' },
    { id: 2, git_url: 'https://example.com/mobile.git' },
  ];
  return t;
}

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

async function renderEditor(canManage: boolean) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  await act(async () => {
    root.render(
      <TeamEditor
        team={team()}
        users={users}
        canManage={canManage}
        onChanged={() => {}}
        loadHistory={async () => history}
      />,
    );
  });
  return { container, root };
}

describe('teams page', () => {
  it('shows teams with members and projects', () => {
    const { container, root } = render(
      <TeamList teams={[team()]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate />,
    );
    const text = container.textContent ?? '';
    expect(text).toContain('core');
    expect(text).toContain('@alice');
    expect(text).toContain('@coder');
    expect(text).toContain('https://example.com/backend.git');
    expect(text).toContain('https://example.com/mobile.git');
    act(() => root.unmount());
  });

  it('участник не создаёт команду: форма создания только у админа', () => {
    const asParticipant = render(
      <TeamList teams={[team()]} selectedId={null} onSelect={() => {}} onChanged={() => {}} canCreate={false} />,
    );
    expect(asParticipant.container.querySelector('input')).toBeNull();
    expect(asParticipant.container.textContent).not.toContain('teams.create');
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
