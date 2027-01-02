import { observer } from 'mobx-react-lite';
import { useState, type FormEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Field } from '@/components/ui/Field';
import { NameForm } from '@/components/core/NameForm';
import { SideList, SideSection, SideTitle } from '@/components/core/SideList';
import { UserName } from '@/components/core/UserName';
import { AgentEditor } from '@/components/project/AgentEditor';
import { User } from '@/models/core';
import {
  agentApi,
  userApi,
  type Agent,
  type AgentPayload,
  type CatalogItem,
  type Llm,
  type McpServer,
} from '@/models/project';
import { useAction } from '@/utils/useAction';

export interface UserListProps {
  users: User[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  /** Глобальный админ: заводит ботов, активирует и деактивирует пользователей. */
  isAdmin: boolean;
  onChanged: () => void;
}

/** Список пользователей — колонка-сайдбар, как список Spaces. Админ заводит
 *  здесь человека с паролем и бота (пользователя без входа). Боты помечены
 *  значком, деактивированные — меткой. */
export const UserList = observer(
  ({ users, selectedId, onSelect, isAdmin, onChanged }: UserListProps) => {
    const { t } = useTranslation();
    const { act } = useAction(onChanged);
    const [userName, setUserName] = useState('');
    const [userPassword, setUserPassword] = useState('');

    const createBot = (name: string) =>
      act(() => userApi.createBot(name), 'users.botCreated', 'users.botCreateError');

    const createUser = async (e: FormEvent) => {
      e.preventDefault();
      const name = userName.trim();
      if (!name || !userPassword) return;
      const create = () => userApi.createUser(name, userPassword);
      if (!(await act(create, 'users.userCreated', 'users.userCreateError'))) return;
      setUserName('');
      setUserPassword('');
    };

    return (
      <SideList
        label={t('navigation.users')}
        items={users}
        selectedId={selectedId}
        onSelect={onSelect}
        testId={() => 'user'}
        empty={t('config.personnelEmpty')}
        header={
          isAdmin && (
            <SideSection>
              <form className="flex flex-col gap-1.5" onSubmit={createUser}>
                <Field
                  className="flex-none"
                  label={t('users.newUserName')}
                  value={userName}
                  onChange={setUserName}
                />
                <Field
                  className="flex-none"
                  type="password"
                  autoComplete="new-password"
                  label={t('users.newUserPassword')}
                  value={userPassword}
                  onChange={setUserPassword}
                />
                <Button type="submit" size="sm" disabled={!userName.trim() || !userPassword}>
                  {t('users.createUser')}
                </Button>
              </form>
              <NameForm label={t('users.newBotName')} button={t('users.createBot')} onSubmit={createBot} />
            </SideSection>
          )
        }
      >
        {(u) => (
          <>
            <div className="flex items-center justify-between gap-2">
              <SideTitle>
                <UserName name={u.name} kind={u.kind} />
              </SideTitle>
              <span className="flex shrink-0 gap-1">
                {u.is_super_user && <Badge variant="warn">{t('users.admin')}</Badge>}
                {!u.active && <Badge variant="warn">{t('users.inactive')}</Badge>}
                {u.banned && <Badge variant="warn">{t('users.banned')}</Badge>}
              </span>
            </div>
            <div className="mt-0.5 text-[11px] text-muted-foreground">
              #{u.id} · {t(u.isBot ? 'users.kindBot' : 'users.kindHuman')}
            </div>
          </>
        )}
      </SideList>
    );
  },
);

export interface UserDetailsProps {
  user: User;
  /** Агент пользователя (у бота — настраивается здесь). */
  agent: Agent | null;
  skills: CatalogItem[];
  connections: Llm[];
  mcpServers: McpServer[];
  /** Глобальный админ: включает/выключает пользователя, настраивает агента бота. */
  isAdmin: boolean;
  /** Текущий пользователь: своего агента он настраивает и включает сам. */
  meId: number | null;
  onChanged: () => void;
}

const newBotAgent = (userId: number): AgentPayload => ({
  user_id: userId,
  description: '',
  max_iterations: 3,
  llm_id: null,
  skills: [],
  mcp: [],
  enabled: true,
});

/** Новый пароль человека: меняет админ, прежний не нужен. */
const PasswordForm = ({ userId, onChanged }: { userId: number; onChanged: () => void }) => {
  const { t } = useTranslation();
  const [password, setPassword] = useState('');
  const { act, busy } = useAction(() => {
    setPassword('');
    onChanged();
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!password || busy) return;
    void act(() => userApi.setPassword(userId, password), 'users.passwordChanged', 'users.passwordError');
  };

  return (
    <form className="mt-3 flex items-center gap-2" onSubmit={submit}>
      <Field
        className="min-w-0 max-w-56"
        type="password"
        autoComplete="new-password"
        label={t('users.newPassword')}
        value={password}
        onChange={setPassword}
      />
      <Button type="submit" variant="outline" size="sm" disabled={!password || busy}>
        {t('users.setPassword')}
      </Button>
    </form>
  );
};

/** Детали выбранного пользователя. Здесь же настраивается его агент: свой —
 *  сам пользователь, агента бота — админ; админ может выключить любого (и
 *  включить только агента бота). Админ включается/выключает и сам пользователя. */
export const UserDetails = observer(
  ({ user, agent, skills, connections, mcpServers, isAdmin, meId, onChanged }: UserDetailsProps) => {
    const { t } = useTranslation();
    const { act, busy } = useAction(onChanged);

    // Настраивать агента может его пользователь (себе) и админ — агенту бота;
    // выключает любой агент его пользователь, а админ — любого, включает
    // админ только агента бота (или своего).
    const canConfigure = (meId !== null && user.id === meId) || (isAdmin && user.isBot);
    const canToggle = agent !== null && (canConfigure || (isAdmin && agent.enabled));
    const showAgent = user.isBot || agent !== null || canConfigure;

    const setActive = () => act(() => userApi.setActive(user.id, !user.active), null, 'users.activeError');
    const unban = () => act(() => userApi.unban(user.id), 'users.unbanned', 'users.unbanError');
    const toggleAgent = (a: Agent) => act(() => agentApi.setEnabled(a.id, !a.enabled), null, 'agents.toggleError');
    const toggleDuty = (a: Agent) => act(() => agentApi.setDuty(a.id, !a.is_duty), null, 'agents.dutyError');
    const setAdmin = (a: Agent, on: boolean) => act(() => agentApi.setAdmin(a.id, on), null, 'agents.adminError');
    const bindAgent = () => act(() => agentApi.create(newBotAgent(user.id)), 'agents.bound', 'agents.bindError');

    return (
      <div className="max-w-2xl" data-testid={`user-details-${user.id}`}>
        <div className="mb-4 flex items-center gap-2">
          <h1 className="text-lg font-semibold text-foreground">
            <UserName name={user.name} kind={user.kind} />
          </h1>
          {user.is_super_user && <Badge variant="warn">{t('users.admin')}</Badge>}
          {!user.active && <Badge variant="warn">{t('users.inactive')}</Badge>}
          {user.banned && <Badge variant="warn">{t('users.banned')}</Badge>}
        </div>
        <Card>
          <CardTitle>
            #{user.id} · {t(user.isBot ? 'users.kindBot' : 'users.kindHuman')}
          </CardTitle>
          <CardMeta>{user.name}</CardMeta>
          {isAdmin && (
            <div className="mt-2 flex flex-wrap gap-2">
              <Button variant="outline" size="sm" onClick={() => void setActive()}>
                {t(user.active ? 'users.deactivate' : 'users.activate')}
              </Button>
              {user.banned && (
                <Button variant="outline" size="sm" disabled={busy} onClick={() => void unban()}>
                  {t('users.unban')}
                </Button>
              )}
            </div>
          )}
          {user.banned && <CardMeta className="mt-2">{t('users.bannedHint')}</CardMeta>}
          {isAdmin && !user.isBot && <PasswordForm userId={user.id} onChanged={onChanged} />}
        </Card>

        {showAgent && (
          <div className="mt-4">
            <div className="mb-2 flex items-center gap-2">
              <h2 className="text-sm font-semibold text-foreground">
                {t(user.isBot ? 'users.botAgent' : 'users.agent')}
              </h2>
              {agent && (
                <>
                  <Badge variant={agent.enabled ? 'ok' : 'warn'}>
                    {t(agent.enabled ? 'agents.on' : 'agents.off')}
                  </Badge>
                  {agent.is_admin && (
                    <Badge variant="warn">{t('agents.adminBadge')}</Badge>
                  )}
                  {agent.is_duty && <Badge variant="info">{t('agents.dutyBadge')}</Badge>}
                </>
              )}
            </div>
            {agent ? (
              <>
                {(canToggle || isAdmin) && (
                  <div className="mb-2 flex flex-wrap gap-2">
                    {canToggle && (
                      <Button variant="outline" size="sm" onClick={() => void toggleAgent(agent)}>
                        {t(agent.enabled ? 'agents.turnOff' : 'agents.turnOn')}
                      </Button>
                    )}
                    {isAdmin && user.isBot && !agent.is_admin && (
                      <Button variant="outline" size="sm" onClick={() => void toggleDuty(agent)}>
                        {t(agent.is_duty ? 'agents.removeDuty' : 'agents.makeDuty')}
                      </Button>
                    )}
                    {isAdmin && agent.is_admin && (
                      <Button variant="outline" size="sm" onClick={() => void setAdmin(agent, false)}>
                        {t('agents.removeAdmin')}
                      </Button>
                    )}
                    {isAdmin && user.isBot && !agent.is_admin && (
                      <ConfirmButton
                        variant="outline"
                        size="sm"
                        dialogTitle={t('agents.adminConfirmTitle', { name: user.name })}
                        dialogMessage={t('agents.adminConfirmMessage')}
                        confirmLabel={t('agents.makeAdmin')}
                        onConfirm={() => setAdmin(agent, true)}
                      >
                        {t('agents.makeAdmin')}
                      </ConfirmButton>
                    )}
                  </div>
                )}
                <AgentEditor
                  // Выключатель меняет агента — форма перечитывает его.
                  key={`${agent.id}-${agent.enabled}`}
                  agent={agent}
                  users={[user]}
                  skills={skills}
                  connections={connections}
                  mcpServers={mcpServers}
                  canEdit={canConfigure}
                  onSaved={onChanged}
                />
              </>
            ) : (
              <Card>
                <CardMeta>{t('users.noAgent')}</CardMeta>
                {canConfigure && (
                  <div className="mt-2">
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => void bindAgent()}
                      disabled={busy}
                    >
                      {t('users.bindAgent')}
                    </Button>
                  </div>
                )}
              </Card>
            )}
          </div>
        )}
      </div>
    );
  },
);
