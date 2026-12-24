import { describe, expect, it, beforeEach, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { NUMBER, ObjectInput, type Query } from 'mobx-model-ui';
import { AppSidebar } from '@/components/core/AppSidebar';
import { AppContext } from '@/store-hooks';
import type { Project } from '@/models/project';
import ConfigHelpPage, { HELP_LANG_KEY } from '@/pages/app/configHelp';
import { renderLoaded } from '@/test/render';

vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: [], load: vi.fn() }, Promise.resolve(true)],
}));

async function renderHelp() {
  return renderLoaded(
    <MemoryRouter initialEntries={['/config/help']}>
      <Routes>
        <Route path="config/help" element={<ConfigHelpPage />} />
      </Routes>
    </MemoryRouter>,
  );
}

/** Меню настроек в сайдбаре. */
const renderSidebar = () => {
  const activeProject = new ObjectInput(NUMBER(), {
    options: { items: [] } as unknown as Query<Project>,
  }) as ObjectInput<Project>;
  return renderLoaded(
    <AppContext.Provider value={{ activeProject }}>
      <MemoryRouter initialEntries={['/config/projects']}>
        <AppSidebar />
      </MemoryRouter>
    </AppContext.Provider>,
  );
};

beforeEach(() => {
  localStorage.clear();
});

describe('ConfigHelpPage', () => {
  it('Settings sidebar has the menu: Spaces, Users, Teams, Skills, Shortcuts, LLM, Profile', async () => {
    const { container } = await renderSidebar();

    expect(container.querySelector('a[href="/spaces"]')?.textContent).toBe('navigation.spaces');
    expect(container.querySelector('a[href="/config/users"]')?.textContent).toBe('navigation.users');
    expect(container.querySelector('a[href="/config/teams"]')?.textContent).toBe('navigation.teams');
    expect(container.querySelector('a[href="/config/skills"]')?.textContent).toBe('navigation.skills');
    expect(container.querySelector('a[href="/config/shortcuts"]')?.textContent).toBe('navigation.shortcuts');
    expect(container.querySelector('a[href="/config/llms"]')?.textContent).toBe('navigation.llms');
    expect(container.querySelector('a[href="/profile"]')?.textContent).toBe('navigation.profile');
  });

  it('Config tab menu has a Shortcuts item opening the shortcuts page', async () => {
    const { container } = await renderSidebar();

    const link = container.querySelector('a[href="/config/shortcuts"]');
    expect(link).not.toBeNull();
    expect(link?.textContent).toBe('navigation.shortcuts');
  });

  it('agent sets are gone from the interface: Config menu has Teams, no Agent Set and no Agents page', async () => {
    const { container } = await renderSidebar();

    expect(container.querySelector('a[href="/config/teams"]')?.textContent).toBe('navigation.teams');
    expect(container.querySelector('a[href="/config/agents"]')).toBeNull();
    expect(container.querySelector('a[href="/config/agent-sets"]')).toBeNull();
    expect(container.textContent).not.toContain('navigation.agentSets');
  });

  it('route /config/help opens the help page', async () => {
    const { container } = await renderHelp();
    const text = container.textContent ?? '';
    expect(text).toContain('Help');
    expect(text).toContain('Команда и агенты');
  });

  it('describes the whole config: Projects, Users, Skills, Teams, LLM', async () => {
    const { container } = await renderHelp();
    const text = container.textContent ?? '';
    for (const name of ['Projects', 'Users', 'Skills', 'Teams', 'LLM']) {
      expect(text).toContain(name);
    }
    expect(text).toContain('Из чего состоит конфиг');
    // Наборов агентов в справке больше нет.
    expect(text).not.toContain('Agent Set');
    expect(text).not.toContain('набор агентов');
  });

  it('shows team composition as a diagram: members without roles (people and bots), agents of users, team projects', async () => {
    const { container } = await renderHelp();
    const diagram = container.querySelector('[data-testid="team-diagram"]');
    expect(diagram).not.toBeNull();
    const text = diagram?.textContent ?? '';
    // Члены команды без ролей: люди и боты (у ботов — значок).
    expect(text).toContain('@alice');
    expect(text).toContain('@bob');
    expect(text).toContain('@coder');
    expect(text).not.toContain('· админ');
    expect(text).not.toContain('· участник');
    expect(text).toContain('боты (без входа, заводит админ)');
    expect(diagram?.querySelectorAll('[data-testid="bot-icon"]').length).toBe(2);
    // Агент у пользователя: замена человека выключена; свои скиллы
    // и подключение к LLM.
    expect(text).toContain('замена, пока человека нет, выключен');
    expect(text).toContain('git-workflow');
    expect(text).toContain('ollama-local');
    expect(text).toContain('дефолтная');
    // Проекты команды.
    expect(text).toContain('backend');
  });

  it('shows an ERP diagram of config entity relationships', async () => {
    const { container } = await renderHelp();
    const diagram = container.querySelector('[data-testid="er-diagram"]');
    expect(diagram).not.toBeNull();
    const text = diagram?.textContent ?? '';

    // Команда: члены и проекты; агент привязан к пользователю.
    expect(text).toContain('члены команды');
    expect(text).toContain('ведёт проекты');
    expect(text).toContain('привязан к пользователю, отвечает за него');
    expect(text).toContain('локальная учётка, человек из SSO (опционально) или бот aga');
    expect(text).toContain('члены без ролей');
    // Агент получает скиллы по имени, выбирает подключение к LLM.
    expect(text).toContain('выдаётся по имени из каталога');
    expect(text).toContain('выбор подключения; без выбора — дефолтная');
    // git проекта — в ядре (заводит админ), SSH-ключа aga нет.
    expect(text).toContain('git в ядре (заводит админ)');
    expect(text).not.toContain('SSH-ключ');
  });

  it('shows Russian on the first open', async () => {
    const { container } = await renderHelp();
    const text = container.textContent ?? '';
    expect(text).toContain('Команда и агенты');
    expect(text).toContain('Из чего состоит конфиг');
  });

  it('switch to English changes the language and the choice persists across remounts', async () => {
    const first = await renderHelp();
    const enBtn = Array.from(first.container.querySelectorAll('button')).find(
      (b) => b.textContent === 'EN',
    );
    expect(enBtn).toBeTruthy();

    act(() => enBtn!.click());

    expect(first.container.textContent).toContain('Teams and agents');
    expect(first.container.textContent).not.toContain('Команда и агенты');
    expect(localStorage.getItem(HELP_LANG_KEY)).toBe('en');

    const second = await renderHelp();
    expect(second.container.textContent).toContain('Teams and agents');
  });

  it('renders the same documentation regardless of configuration: a static page, no data', async () => {
    const { container } = await renderHelp();
    const text = container.textContent ?? '';
    // Страница не ждёт никаких данных: контент есть сразу, спиннера нет.
    expect(text).not.toContain('Загрузка…');
    expect(text).toContain('Команда и агенты');
    expect(text).toContain('Из чего состоит конфиг');
  });
});