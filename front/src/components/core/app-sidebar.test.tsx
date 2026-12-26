import { act } from 'react';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { NUMBER, ObjectInput, type Query } from 'mobx-model-ui';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AppContext } from '@/store-hooks';
import type { Project } from '@/models/project';
import { AppSidebar } from './AppSidebar';
import { click, openTechDetails, renderLoaded, techDetails } from '@/test/render';

const { me, openPrivateChat } = vi.hoisted(() => ({
  me: { is_admin: false, user: null },
  openPrivateChat: vi.fn(async () => ({ id: 77 })),
}));
vi.mock('@/services/me', () => ({ default: me }));
vi.mock('@/models/chat', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/models/chat')>()),
  openPrivateChat,
}));

let chats: object[];
const projectChats = [
  { id: 10, title: 'Бэкенд', state: 'OPEN', project_id: 1 },
  { id: 20, title: 'Мобильный', state: 'OPEN', project_id: 2 },
];
vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: chats, load: vi.fn() }, Promise.resolve(true)],
}));

let place = '';
const Probe = () => {
  const location = useLocation();
  place = location.pathname + location.search;
  return null;
};

async function renderAt(url: string, project?: number) {
  const activeProject = new ObjectInput(NUMBER(), {
    options: {
      items: [
        { id: 1, name: 'backend' },
        { id: 2, name: 'mobile' },
      ],
    } as unknown as Query<Project>,
  }) as ObjectInput<Project>;
  if (project !== undefined) activeProject.set(project);
  const { container } = await renderLoaded(
    <AppContext.Provider value={{ activeProject }}>
      <MemoryRouter initialEntries={[url]}>
        <AppSidebar />
        <Probe />
      </MemoryRouter>
    </AppContext.Provider>,
  );
  const rows = () => [...container.querySelectorAll<HTMLElement>('[data-testid="chat-row"]')];
  return {
    container,
    activeProject,
    rows,
    titles: () => rows().map((r) => r.textContent),
  };
}

describe('AppSidebar: чаты', () => {
  beforeEach(() => {
    localStorage.clear();
    me.is_admin = false;
    chats = projectChats;
  });

  it('видны чаты проекта; переход в чат сохраняет проект в адресе', async () => {
    const { rows, titles } = await renderAt('/chat?project=2', 2);
    expect(titles()).toHaveLength(1);
    expect(titles()[0]).toContain('Мобильный');
    await act(async () => rows()[0].click());
    expect(place).toBe('/chat/20?project=2');
  });

  it('чат, открытый по ссылке, выбирает свой проект; дальше проект меняет человек', async () => {
    const { activeProject, titles } = await renderAt('/chat/20');
    expect(activeProject.value).toBe(2);
    expect(titles()[0]).toContain('Мобильный');
    await act(async () => activeProject.set(1));
    expect(activeProject.value).toBe(1);
  });

  it('закрытый чат виден при любом проекте и проекта не меняет', async () => {
    chats = [...projectChats, { id: 30, title: 'Базы', state: 'OPEN', project_id: null }];
    const { container, activeProject, titles } = await renderAt('/chat/30?project=2', 2);
    expect(titles().map((title) => title?.slice(0, 4))).toEqual(['Базы', 'Моби']);
    expect(container.textContent).toContain('chat.groupPrivate');
    expect(activeProject.value).toBe(2);
  });

  it('суперпользователь открывает закрытый чат с суперадмином, участнику кнопки нет', async () => {
    const button = (root: HTMLElement) =>
      root.querySelector<HTMLElement>('[aria-label="chat.newPrivateChat"]');
    expect(button((await renderAt('/chat?project=2', 2)).container)).toBeNull();
    me.is_admin = true;
    const { container } = await renderAt('/chat?project=2', 2);
    await act(async () => button(container)!.click());
    expect(openPrivateChat).toHaveBeenCalledOnce();
    expect(place).toBe('/chat/77?project=2');
  });
});

it('меню настроек админа ведёт во все разделы, включая MCP и справку', async () => {
  me.is_admin = true;
  const { container } = await renderAt('/config/projects');
  const links = [...container.querySelectorAll('nav a')].map((a) => a.getAttribute('href'));
  expect(links).toEqual([
    '/spaces',
    '/config/projects',
    '/config/users',
    '/config/teams',
    '/config/skills',
    '/config/shortcuts',
    '/config/llms',
    '/config/mcp',
    '/profile',
    '/config/help',
  ]);
});

describe('AppSidebar: настройки участника', () => {
  const paths = (root: ParentNode) =>
    [...root.querySelectorAll('nav a')].map((a) => a.getAttribute('href'));
  const settings = (root: ParentNode) => root.querySelector('[aria-label="navigation.settings"]')!;

  beforeEach(() => {
    localStorage.clear();
    me.is_admin = false;
    chats = projectChats;
  });

  it('участнику настройки открываются на проектах, а не на Spaces', async () => {
    const { container } = await renderAt('/chat?project=2', 2);
    await click(settings(container));
    expect(place).toBe('/config/projects?project=2');
  });

  it('в меню настроек участник находит Spaces в свёрнутых «Технических деталях»', async () => {
    const { container } = await renderAt('/config/projects');
    const details = techDetails(container)!;
    expect(details.open).toBe(false);
    expect(paths(container)[0]).toBe('/config/projects');
    const spaces = [...container.querySelectorAll('nav a[href="/spaces"]')];
    expect(spaces).toHaveLength(1);
    expect(details.contains(spaces[0])).toBe(true);

    await openTechDetails(container);
    expect(details.open).toBe(true);
    await click(spaces[0]);
    expect(place).toBe('/spaces');
  });

  it.each(['/spaces/1', '/spaces/1/changes', '/files?space=1'])(
    'на странице станции (%s) «Технические детали» в меню раскрыты',
    async (url) => {
      const { container } = await renderAt(url);
      expect(techDetails(container)!.open).toBe(true);
    },
  );

  it('админ видит Spaces сразу, ничего не раскрывая', async () => {
    me.is_admin = true;
    const { container } = await renderAt('/chat?project=2', 2);
    await click(settings(container));
    expect(place).toBe('/spaces?project=2');
    expect(paths(container)[0]).toBe('/spaces?project=2');
    expect(techDetails(container)).toBeNull();
  });
});
