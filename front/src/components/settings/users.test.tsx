import { beforeEach, describe, expect, it, vi } from 'vitest';
import { UserDetails, UserList, type UserDetailsProps, type UserListProps } from './PersonnelPanel';
import { User } from '@/models/core';
import { Agent, type Llm, type McpServer } from '@/models/project';
import http from '@/services/http';
import { click, field, press, render, type } from '@/test/render';

vi.mock('@/services/http', () => ({
  default: {
    get: vi.fn(),
    post: vi.fn(async () => ({ data: {} })),
    patch: vi.fn(async () => ({ data: {} })),
  },
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false, user: null } }));
vi.mock('@/utils/toaster', () => ({ toaster: { show: vi.fn() } }));

beforeEach(() => {
  vi.clearAllMocks();
});

const alice = new User({ id: 2, name: 'alice', kind: 'human', active: true });
const coder = new User({ id: 4, name: 'coder', kind: 'bot', active: true });
const carol = new User({ id: 6, name: 'carol', kind: 'human', active: false });

const agentOf = (id: number, user: User, enabled = true) =>
  new Agent({
    id,
    user_id: user.id,
    user_name: user.name,
    description: 'Правила бота',
    max_iterations: 5,
    llm_id: null,
    skills: ['review'],
    mcp: ['gh'],
    enabled,
    is_admin: false,
  });
const botAgent = agentOf(1, coder);
const aliceAgentDisabled = agentOf(2, alice, false);
const aliceAgentEnabled = agentOf(3, alice);

const newAgentOf = (userId: number) => ({
  user_id: userId,
  description: '',
  max_iterations: 3,
  llm_id: null,
  skills: [],
  mcp: [],
  enabled: true,
});

const buttonTexts = (container: HTMLElement) =>
  Array.from(container.querySelectorAll('button')).map((b) => b.textContent);

describe('users list', () => {
  const showList = (props: Partial<UserListProps>) =>
    render(
      <UserList
        users={[alice, coder, carol]}
        selectedId={null}
        onSelect={() => {}}
        isAdmin={false}
        onChanged={() => {}}
        {...props}
      />,
    ).container;

  it('shows people and bots: the bot is marked, the deactivated one too; click selects', async () => {
    const onSelect = vi.fn();
    const cards = showList({ onSelect }).querySelectorAll('[data-testid="user"]');
    expect(cards.length).toBe(3);
    expect(cards[1].querySelector('[data-testid="bot-icon"]')).not.toBeNull();
    expect(cards[0].querySelector('[data-testid="bot-icon"]')).toBeNull();
    expect(cards[2].textContent).toContain('users.inactive');
    await click(cards[1]);
    expect(onSelect).toHaveBeenCalledWith(4);
  });

  it('админ создаёт бота', async () => {
    const onChanged = vi.fn();
    const container = showList({ isAdmin: true, onChanged });
    type(field(container, 'users.newBotName'), 'helper');
    await press(container, 'users.createBot');
    expect(http.post).toHaveBeenCalledWith('/users', { name: 'helper' });
    expect(onChanged).toHaveBeenCalled();
  });

  it('админ заводит человека с паролем, форма очищается', async () => {
    const onChanged = vi.fn();
    const container = showList({ isAdmin: true, onChanged });
    type(field(container, 'users.newUserName'), ' dave ');
    type(field(container, 'users.newUserPassword'), 'dave pass');
    await press(container, 'users.createUser');
    expect(http.post).toHaveBeenCalledWith('/users/local', { name: 'dave', password: 'dave pass' });
    expect(onChanged).toHaveBeenCalled();
    expect(field(container, 'users.newUserName').value).toBe('');
    expect(field(container, 'users.newUserPassword').value).toBe('');
  });

  it('участник никого не заводит: в списке только пользователи', () => {
    const container = showList({});
    expect(container.querySelector('input')).toBeNull();
    expect(container.querySelectorAll('button:not([data-testid="user"])')).toHaveLength(0);
  });
});

describe('user details', () => {
  /** Детали пользователя глазами админа (id 3), который не он сам. */
  const show = (props: Partial<UserDetailsProps> & { user: User }) =>
    render(
      <UserDetails
        agent={null}
        skills={[{ id: 1, name: 'review', content: 'чеклист', deleted: false }]}
        connections={[{ id: 1, name: 'ollama-local' }] as Llm[]}
        mcpServers={[{ id: 1, name: 'gh', transport: 'http' }] as McpServer[]}
        isAdmin
        meId={3}
        onChanged={() => {}}
        {...props}
      />,
    ).container;

  it('админ деактивирует и активирует пользователя', async () => {
    const onChanged = vi.fn();
    const container = show({ user: alice, onChanged });
    expect(container.textContent).not.toContain('users.botAgent');
    await press(container, 'users.deactivate');
    expect(http.post).toHaveBeenCalledWith('/users/2/active', { active: false });
    expect(onChanged).toHaveBeenCalled();
    await press(show({ user: carol }), 'users.activate');
    expect(http.post).toHaveBeenCalledWith('/users/6/active', { active: true });
  });

  it('забаненного за неверные пароли видно, а бан снимает только админ', async () => {
    const dave = new User({ id: 8, name: 'dave', kind: 'human', banned: true });
    expect(buttonTexts(show({ user: dave, isAdmin: false }))).not.toContain('users.unban');
    expect(buttonTexts(show({ user: alice }))).not.toContain('users.unban');

    const onChanged = vi.fn();
    const container = show({ user: dave, onChanged });
    expect(container.textContent).toContain('users.bannedHint');
    await press(container, 'users.unban');
    expect(http.post).toHaveBeenCalledWith('/users/8/unban');
    expect(onChanged).toHaveBeenCalled();
  });

  it('бот: в деталях настраивается агент (скиллы, описание) и выключается', async () => {
    const onChanged = vi.fn();
    const container = show({ user: coder, agent: botAgent, onChanged });
    expect(container.textContent).toContain('users.botAgent');
    expect(container.textContent).toContain('agents.on');
    expect(field(container, 'skill review').checked).toBe(true);
    expect(field(container, 'MCP gh').checked).toBe(true);
    expect(field(container, 'agents.rulesPlaceholder').value).toBe('Правила бота');

    await press(container, 'agents.turnOff');
    expect(http.post).toHaveBeenCalledWith('/agents/1/enabled', { enabled: false });
    expect(onChanged).toHaveBeenCalled();
  });

  it('бот без агента: админ привязывает агента', async () => {
    const onChanged = vi.fn();
    const helper = new User({ id: 7, name: 'helper', kind: 'bot', active: true });
    const container = show({ user: helper, onChanged });
    expect(container.textContent).toContain('users.noAgent');
    await press(container, 'users.bindAgent');
    expect(http.post).toHaveBeenCalledWith('/agents', newAgentOf(7));
    expect(onChanged).toHaveBeenCalled();
  });

  it('участник видит настройки бота только для просмотра, без кнопок', () => {
    const container = show({ user: coder, agent: botAgent, isAdmin: false, meId: 2 });
    expect(buttonTexts(container)).toEqual([]);
    expect(container.querySelector('fieldset')?.disabled).toBe(true);
  });

  it('человек привязывает и настраивает своего агента сам, без админа', async () => {
    const own = { user: alice, isAdmin: false, meId: 2 };
    const none = show(own);
    expect(none.textContent).toContain('users.agent');
    await press(none, 'users.bindAgent');
    expect(http.post).toHaveBeenCalledWith('/agents', newAgentOf(2));

    const container = show({ ...own, agent: aliceAgentDisabled });
    expect(container.querySelector('fieldset')?.disabled).toBe(false);
    expect(buttonTexts(container)).toEqual(['agents.turnOn', 'agents.save']);
  });

  it('админ выключает агента человека, но не включает и не настраивает', () => {
    const enabled = show({ user: alice, agent: aliceAgentEnabled });
    expect(buttonTexts(enabled)).toContain('agents.turnOff');
    expect(buttonTexts(enabled)).not.toContain('agents.save');
    expect(enabled.querySelector('fieldset')?.disabled).toBe(true);

    const disabled = show({ user: alice, agent: aliceAgentDisabled });
    expect(buttonTexts(disabled)).not.toContain('agents.turnOn');
    expect(buttonTexts(disabled)).not.toContain('agents.turnOff');
    expect(disabled.textContent).toContain('agents.off');
  });

  it('админ назначает бота ботом-админом — после подтверждения — и снимает', async () => {
    const container = show({ user: coder, agent: botAgent });
    await press(container, 'agents.makeAdmin');
    expect(http.post).not.toHaveBeenCalled();
    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    await press(dialog, 'agents.makeAdmin');
    expect(http.post).toHaveBeenCalledWith('/agents/1/admin', { admin: true });

    const agent = agentOf(9, coder);
    agent.is_admin = true;
    const appointed = show({ user: coder, agent });
    expect(appointed.textContent).toContain('agents.adminBadge');
    await press(appointed, 'agents.removeAdmin');
    expect(http.post).toHaveBeenCalledWith('/agents/9/admin', { admin: false });
  });

  it('агента человека ботом-админом не назначить, а участнику — никого: кнопки нет', () => {
    const person = show({ user: alice, agent: aliceAgentEnabled });
    expect(buttonTexts(person)).not.toContain('agents.makeAdmin');
    const seen = show({ user: coder, agent: botAgent, isAdmin: false, meId: 2 });
    expect(buttonTexts(seen)).not.toContain('agents.makeAdmin');
  });

  it('скиллы боту-админу назначают, как любому боту, а дежурным — нет', () => {
    const agent = agentOf(11, coder);
    agent.is_admin = true;
    const container = show({ user: coder, agent });
    expect(field(container, 'skill review')).not.toBeNull();
    expect(buttonTexts(container)).not.toContain('agents.makeDuty');
  });

  it('админ назначает бота дежурным и снимает; у дежурного есть пометка', async () => {
    const container = show({ user: coder, agent: botAgent });
    expect(container.textContent).not.toContain('agents.dutyBadge');
    await press(container, 'agents.makeDuty');
    expect(http.post).toHaveBeenCalledWith('/agents/1/duty', { duty: true });

    const agent = agentOf(10, coder);
    agent.is_duty = true;
    const onDuty = show({ user: coder, agent });
    expect(onDuty.textContent).toContain('agents.dutyBadge');
    await press(onDuty, 'agents.removeDuty');
    expect(http.post).toHaveBeenCalledWith('/agents/10/duty', { duty: false });
  });

  it('дежурным не назначить агента человека, а участнику — никого: кнопки нет', () => {
    const person = show({ user: alice, agent: aliceAgentEnabled });
    expect(buttonTexts(person)).not.toContain('agents.makeDuty');
    const seen = show({ user: coder, agent: botAgent, isAdmin: false, meId: 2 });
    expect(buttonTexts(seen)).not.toContain('agents.makeDuty');
  });

  it('пароль меняет только админ и только человеку: у бота входа нет', async () => {
    expect(field(show({ user: alice, isAdmin: false }), 'users.newPassword')).toBeNull();
    expect(field(show({ user: coder }), 'users.newPassword')).toBeNull();

    const onChanged = vi.fn();
    const admin = show({ user: alice, onChanged });
    // Пробелы — часть пароля, их не обрезаем.
    type(field(admin, 'users.newPassword'), ' new pass ');
    await press(admin, 'users.setPassword');
    expect(http.post).toHaveBeenCalledWith('/users/2/password', { password: ' new pass ' });
    expect(field(admin, 'users.newPassword').value).toBe('');
    // Новый пароль снимает бан — страница перечитывает пользователя.
    expect(onChanged).toHaveBeenCalled();
  });
});
