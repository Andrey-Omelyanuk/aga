import {
  Team,
  type Agent,
  type CatalogItem,
  type Llm,
  type McpServer,
  type TeamHistoryEntry,
} from '@/models/project';
import { User } from '@/models/core';

// Данные для историй Storybook: команды, агенты, пользователи. Команда и
// пользователь — с прототипом модели (компоненты зовут `hasMember`, `isBot`),
// без конструктора: тот кладёт объект в кэш mobx-model-ui по id.
const asTeam = (data: Pick<Team, 'id' | 'name' | 'members' | 'projects'>): Team =>
  Object.assign(Object.create(Team.prototype) as Team, data);

export const storyTeams: Team[] = [
  asTeam({
    id: 1,
    name: 'core',
    members: [
      { user_id: 3, name: 'bob', kind: 'human' },
      { user_id: 2, name: 'alice', kind: 'human' },
      { user_id: 4, name: 'coder', kind: 'bot' },
      { user_id: 5, name: 'reviewer', kind: 'bot' },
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
      { user_id: 3, name: 'bob', kind: 'human' },
      { user_id: 2, name: 'alice', kind: 'human' },
      { user_id: 4, name: 'coder', kind: 'bot' },
    ],
    projects: [{ id: 3, git_url: 'git@github.com:Andrey-Omelyanuk/mobx-model-ui.git' }],
  }),
];

const asUser = (data: Pick<User, 'id' | 'name' | 'kind' | 'is_super_user' | 'active'>): User =>
  Object.assign(Object.create(User.prototype) as User, data);

export const storyUsers: User[] = [
  asUser({ id: 2, name: 'alice', kind: 'human', is_super_user: false, active: true }),
  asUser({ id: 3, name: 'bob', kind: 'human', is_super_user: true, active: true }),
  asUser({ id: 4, name: 'coder', kind: 'bot', is_super_user: false, active: true }),
  asUser({ id: 5, name: 'reviewer', kind: 'bot', is_super_user: false, active: true }),
  asUser({ id: 6, name: 'carol', kind: 'human', is_super_user: false, active: false }),
];

export const storyTeamHistory: TeamHistoryEntry[] = [
  { id: 1, action: 'added', user_id: 3, user_name: 'bob', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:00:00Z' },
  { id: 2, action: 'added', user_id: 2, user_name: 'alice', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:01:00Z' },
  { id: 3, action: 'added', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-05T09:02:00Z' },
  { id: 4, action: 'removed', user_id: 6, user_name: 'carol', actor_id: 3, actor_name: 'bob', created_at: '2026-12-06T10:30:00Z' },
];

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
