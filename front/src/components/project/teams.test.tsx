import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { TeamList } from './TeamList';
import { Team } from '@/models/project';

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
});
