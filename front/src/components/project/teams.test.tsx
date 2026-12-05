import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { TeamList } from './TeamList';
import { TeamEditor } from './TeamEditor';
import { Team } from '@/models/project';
import { User } from '@/models/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Модели mobx-model-ui кэшируются по id — каждой команде теста свой id.
let nextId = 1;

function team(): Team {
  const t = new Team();
  t.id = nextId++;
  t.name = 'core';
  t.members = [
    { user_id: 2, name: 'alice', role: 'admin' },
    { user_id: 4, name: 'coder', role: 'member' },
  ];
  t.projects = [
    { id: 1, git_url: 'https://example.com/backend.git' },
    { id: 2, git_url: 'https://example.com/mobile.git' },
  ];
  return t;
}

function user(id: number, name: string): User {
  const u = new User();
  u.id = id;
  u.name = name;
  u.kind = 'human';
  return u;
}

function render(node: React.ReactNode) {
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  act(() => root.render(node));
  return { container, root };
}

describe('teams page', () => {
  it('shows teams with members, roles and projects', () => {
    const { container, root } = render(
      <TeamList teams={[team()]} selectedId={null} onSelect={() => {}} onChanged={() => {}} />,
    );
    const text = container.textContent ?? '';
    expect(text).toContain('core');
    expect(text).toContain('@alice · teams.role.admin');
    expect(text).toContain('@coder · teams.role.member');
    expect(text).toContain('https://example.com/backend.git');
    expect(text).toContain('https://example.com/mobile.git');
    act(() => root.unmount());
  });

  it('team admin manages members and roles; a member only sees them', () => {
    const users = [user(2, 'alice'), user(3, 'bob'), user(4, 'coder')];
    const shown = team();
    const admin = render(
      <TeamEditor team={shown} users={users} canManage onChanged={() => {}} />,
    );
    // Роль — выбором, кандидаты в команду — только не члены.
    expect(admin.container.querySelector('select[aria-label="teams.roleOf"]')).not.toBeNull();
    const candidates = Array.from(
      admin.container.querySelectorAll('select[aria-label="teams.newMember"] option'),
    ).map((o) => o.textContent);
    expect(candidates).toContain('@bob');
    expect(candidates).not.toContain('@alice');
    expect(admin.container.textContent).toContain('teams.removeMember');
    act(() => admin.root.unmount());

    const member = render(
      <TeamEditor team={shown} users={users} canManage={false} onChanged={() => {}} />,
    );
    expect(member.container.querySelector('select')).toBeNull();
    expect(member.container.textContent).not.toContain('teams.removeMember');
    expect(member.container.textContent).toContain('@alice');
    expect(member.container.textContent).toContain('teams.role.admin');
    act(() => member.root.unmount());
  });
});
