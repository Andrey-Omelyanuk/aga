import { act } from 'react';
import { BrowserRouter, Route, Routes, useLocation } from 'react-router-dom';
import { beforeEach, describe, expect, it, vi } from 'vitest';

// Макет, сайдбар и стартовый экран — настоящие; подменены только ядро (http),
// вход и websocket.
const { db, me } = vi.hoisted(() => ({
  db: {} as Record<string, unknown[]>,
  me: {
    init: async () => {},
    show_login: false,
    anonymous: false,
    is_admin: false,
    user: { id: 2, name: 'alice', kind: 'human', is_super_user: false },
  },
}));
vi.mock('@/services/http', () => ({
  API_BASE: 'http://api.test',
  TOKEN_KEY: 'aga_token',
  default: {
    get: vi.fn(async (url: string) => {
      const items = db[url.split('?')[0].replace(/^\//, '')];
      if (!items) throw new Error(`нет ответа для ${url}`);
      return { data: items };
    }),
    post: vi.fn(async (url: string, body: Record<string, unknown>) => {
      if (url !== '/projects') throw new Error(`нет ответа для ${url}`);
      const project = { id: 1, ...body };
      db.projects = [...db.projects, project];
      return { data: project };
    }),
  },
}));
vi.mock('@/services/me', () => ({ default: me }));
vi.mock('@/services/pub-sub', () => ({
  default: { init: async () => {}, on_event: () => () => {} },
}));

import http from '@/services/http';
import { Chat } from '@/models/chat';
import { User } from '@/models/core';
import { Agent, Llm, Project, Team } from '@/models/project';
import AppLayout from './layout';
import { click, field, press, renderLoaded, type } from '@/test/render';

const human = { id: 2, name: 'alice', kind: 'human' };
const bot = { id: 5, name: 'coder', kind: 'bot' };
const settings = { id: 9, name: 'settings', team_ids: [], is_settings: true };
const core = { id: 1, name: 'core', members: [{ user_id: 2, name: 'alice', kind: 'human' }], projects: [] };

let box: HTMLElement;
let address = '';
const Address = () => {
  address = useLocation().pathname;
  return <p data-testid="page">страница</p>;
};

async function open(path = '/chat', ready: () => unknown = start) {
  // Выбранный проект живёт в адресе страницы — роутер настоящий.
  window.history.replaceState(null, '', path);
  const view = await renderLoaded(
    <BrowserRouter>
      <Routes>
        <Route element={<AppLayout />}>
          <Route path="*" element={<Address />} />
        </Route>
      </Routes>
    </BrowserRouter>,
  );
  box = view.container;
  await until(ready);
}

/** Дождаться данных: Query откладывает загрузку, а экран грузит своё после
 *  списка проектов. */
async function until(ready: () => unknown) {
  for (let i = 0; i < 100 && !ready(); i++) {
    await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
  }
  expect(ready()).toBeTruthy();
}

const start = () => box.querySelector('[data-testid="start-screen"]');
const step = (key: string) => box.querySelector<HTMLElement>(`[data-testid="start-step-${key}"]`)!;
const STEPS = ['llm', 'bot', 'team', 'project'];
const done = () => STEPS.filter((key) => step(key).textContent!.includes('start.done'));
const button = (label: string) =>
  [...box.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label || b.textContent === label);

describe('стартовый экран', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    for (const model of [Chat, User, Agent, Llm, Project, Team]) model.getModelDescriptor().cache.clear();
    Object.assign(db, { projects: [], chats: [], teams: [], llms: [], users: [human], agents: [] });
    me.is_admin = false;
  });

  it('без проектов на месте чатов открывается стартовый экран', async () => {
    await open('/chat');
    expect(start()).not.toBeNull();
    // Создавать и искать чаты пока негде.
    expect(button('chat.newChat')).toBeUndefined();
    expect(box.querySelector('[data-testid="page"]')).toBeNull();
  });

  it('стартовый экран не считает проект настроек первым проектом', async () => {
    me.is_admin = true;
    db.projects = [settings];
    await open('/chat');
    expect(start()).not.toBeNull();
    expect(step('project').textContent).not.toContain('start.done');
    // Выбор в адресе не появился сам.
    expect(window.location.search).not.toContain('project=9');
  });

  it('проект настроек админ открывает и без проектов людей', async () => {
    me.is_admin = true;
    db.projects = [settings];
    await open('/chat');
    await click(button('start.openSettings')!);
    await until(() => !start() && button('chat.newChat')?.disabled === false);
    expect(window.location.search).toContain('project=9');
  });

  it('чат настроек открывается по ссылке и без проектов людей', async () => {
    me.is_admin = true;
    db.projects = [settings];
    db.chats = [{ id: 7, title: 'Базы', state: 'OPEN', project_id: 9, is_private: true }];
    await open('/chat/7', () => box.querySelector('[data-testid="page"]'));
    expect(start()).toBeNull();
    expect(address).toBe('/chat/7');
  });

  it('с проектом людей выбран он, а не проект настроек', async () => {
    me.is_admin = true;
    db.projects = [settings, { id: 10, name: 'app', team_ids: [1] }];
    await open('/chat', () => window.location.search.includes('project='));
    expect(window.location.search).toContain('project=10');
  });

  it('страницы настроек без проектов открываются как обычно', async () => {
    await open('/config/teams', () => button('navigation.chats'));
    expect(start()).toBeNull();
    expect(address).toBe('/config/teams');
    // Возврат к чатам не заблокирован.
    expect(button('navigation.chats')!.disabled).toBe(false);
  });

  it('админ видит на стартовом экране шаги: LLM, бот, команда, проект', async () => {
    me.is_admin = true;
    await open();
    const keys = [...box.querySelectorAll<HTMLElement>('[data-testid^="start-step-"]')].map((s) =>
      s.dataset.testid!.replace('start-step-', ''),
    );
    expect(keys).toEqual(STEPS);
  });

  it('сделанный шаг на стартовом экране отмечен', async () => {
    me.is_admin = true;
    db.llms = [{ id: 1, name: 'ollama' }];
    db.teams = [core];
    await open();
    expect(done()).toEqual(['llm', 'team']);
  });

  it('шаг «бот» не сделан, пока у бота нет агента', async () => {
    me.is_admin = true;
    db.users = [human, bot];
    // Агент человека шаг не закрывает.
    db.agents = [{ id: 1, user_id: human.id, enabled: true }];
    await open();
    expect(done()).toEqual([]);
    db.agents = [{ id: 2, user_id: bot.id, enabled: true }];
    await open();
    expect(done()).toEqual(['bot']);
  });

  it('шаг стартового экрана ведёт на страницу, где его делают', async () => {
    me.is_admin = true;
    await open();
    expect(STEPS.map((key) => step(key).querySelector('a')!.getAttribute('href'))).toEqual([
      '/config/llms',
      '/config/users',
      '/config/teams',
      '/config/projects',
    ]);
    await click(step('team').querySelector('a')!);
    expect(address).toBe('/config/teams');
  });

  it('шаги LLM и бот помечены необязательными: без них люди переписываются сами', async () => {
    me.is_admin = true;
    db.teams = [core];
    await open();
    const optional = STEPS.filter((key) => step(key).textContent!.includes('start.optional'));
    expect(optional).toEqual(['llm', 'bot']);
    // LLM и бота нет, а первый проект уже можно создать.
    expect(button('projects.addProject')).toBeDefined();
  });

  it('член команды создаёт первый проект прямо со стартового экрана', async () => {
    db.teams = [core, { id: 2, name: 'чужая', members: [], projects: [] }];
    await open();
    expect(start()!.textContent).toContain('start.memberIntro');
    // Шаги админа участнику не показываем; чужую команду не предлагаем.
    expect(step('llm')).toBeNull();
    expect(box.querySelector('[data-testid="start-screen"] select')).toBeNull();
    type(field(box, 'projects.namePlaceholder'), 'backend');
    await press(box, 'projects.addProject');
    expect(http.post).toHaveBeenCalledWith('/projects', { name: 'backend', team_id: 1 });
  });

  it('участник без команды видит, что проектов нет и добавить его в команду может админ', async () => {
    db.teams = [{ id: 2, name: 'чужая', members: [], projects: [] }];
    await open();
    expect(start()!.textContent).toContain('start.noTeam');
    expect(button('projects.addProject')).toBeUndefined();
  });

  it('команды не загрузились — стартовый экран не говорит, что человек не в команде', async () => {
    delete db.teams;
    await open('/chat', () => box.textContent!.includes('start.loadError'));
    expect(box.textContent).not.toContain('start.noTeam');
  });

  it('после создания первого проекта на месте чатов появляется кнопка «Новый чат»', async () => {
    db.teams = [core];
    // Адрес чата из прежней базы: после создания — список чатов, а не он.
    await open('/chat/7');
    type(field(box, 'projects.namePlaceholder'), 'backend');
    await press(box, 'projects.addProject');
    await until(() => !start() && button('chat.newChat')?.disabled === false);
    expect(address).toBe('/chat');
  });
});
