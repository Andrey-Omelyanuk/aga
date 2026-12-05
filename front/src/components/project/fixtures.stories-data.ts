import { Team, type Agent, type CatalogItem, type Llm, type McpServer } from '@/models/project';
import type { User } from '@/models/core';

// Данные для историй Storybook: команды, агенты, пользователи. Команда — с
// прототипом Team (компоненты зовут `roleOf`), без конструктора модели: тот
// кладёт объект в кэш mobx-model-ui по id.
const asTeam = (data: Pick<Team, 'id' | 'name' | 'members' | 'projects'>): Team =>
  Object.assign(Object.create(Team.prototype) as Team, data);

export const storyTeams: Team[] = [
  asTeam({
    id: 1,
    name: 'core',
    members: [
      { user_id: 2, name: 'alice', role: 'admin' },
      { user_id: 3, name: 'bob', role: 'member' },
      { user_id: 4, name: 'coder', role: 'member' },
      { user_id: 5, name: 'reviewer', role: 'member' },
    ],
    projects: [
      { id: 1, git_url: 'https://example.com/backend.git' },
      { id: 2, git_url: 'https://example.com/mobile.git' },
    ],
  }),
  asTeam({
    id: 2,
    name: 'ui',
    members: [
      { user_id: 2, name: 'alice', role: 'admin' },
      { user_id: 4, name: 'coder', role: 'member' },
    ],
    projects: [{ id: 3, git_url: 'git@github.com:Andrey-Omelyanuk/mobx-model-ui.git' }],
  }),
];

export const storyUsers = [
  { id: 2, name: 'alice', kind: 'human', is_super_user: false },
  { id: 3, name: 'bob', kind: 'human', is_super_user: true },
  { id: 4, name: 'coder', kind: 'human', is_super_user: false },
  { id: 5, name: 'reviewer', kind: 'human', is_super_user: false },
  { id: 6, name: 'carol', kind: 'human', is_super_user: false },
] as User[];

export const storyAgents = [
  {
    id: 1,
    user_id: 4,
    user_name: 'coder',
    description: 'Разработчик: API, БД, интеграции.',
    tools: ['cat', 'ls', 'git'],
    max_iterations: 5,
    llm_id: 1,
    skills: ['git-workflow'],
    mcp: ['gh'],
    enabled: true,
  },
  {
    id: 2,
    user_id: 2,
    user_name: 'alice',
    description: 'Замена alice, пока её нет.',
    tools: ['cat', 'grep'],
    max_iterations: 5,
    llm_id: null,
    skills: [],
    mcp: [],
    enabled: false,
  },
] as Agent[];

export const storySkills: CatalogItem[] = [
  { id: 1, name: 'git-workflow', content: 'Ветки feature/*', deleted: false },
  { id: 2, name: 'code-review', content: 'Чеклист ревью', deleted: false },
];

export const storyConnections = [
  { id: 1, name: 'ollama-local', api_url: 'http://ollama:11434/v1', has_api_key: false, model_name: 'granite4:tiny-h', is_default: true, native_tools: true },
] as Llm[];

export const storyMcpServers = [
  { id: 1, name: 'gh', transport: 'http', url: 'http://mcp/gh', command: '', has_api_key: true },
] as unknown as McpServer[];
