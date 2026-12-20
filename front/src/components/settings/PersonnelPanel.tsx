import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { EmptyState } from '@/components/ui/tabs';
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
import { cn } from '@/lib/utils';
import { toaster } from '@/utils/toaster';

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
    const [botName, setBotName] = useState('');
    const [userName, setUserName] = useState('');
    const [userPassword, setUserPassword] = useState('');

    const createBot = async () => {
      const name = botName.trim();
      if (!name) return;
      try {
        await userApi.createBot(name);
        toaster.show({ message: t('users.botCreated'), intent: 'success' });
        setBotName('');
        onChanged();
      } catch {
        toaster.show({ message: t('users.botCreateError'), intent: 'danger' });
      }
    };

    const createUser = async () => {
      const name = userName.trim();
      if (!name || !userPassword) return;
      try {
        await userApi.createUser(name, userPassword);
        toaster.show({ message: t('users.userCreated'), intent: 'success' });
        setUserName('');
        setUserPassword('');
        onChanged();
      } catch {
        toaster.show({ message: t('users.userCreateError'), intent: 'danger' });
      }
    };

    return (
      <div
        aria-label={t('navigation.users')}
        className="flex w-56 shrink-0 flex-col border-r border-border bg-background sm:w-64"
      >
        {isAdmin && (
          <div className="space-y-2 border-b border-border p-2">
            <div className="flex flex-col gap-1.5">
              <Input
                placeholder={t('users.newUserName')}
                aria-label={t('users.newUserName')}
                value={userName}
                onChange={(e) => setUserName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') void createUser();
                }}
              />
              <Input
                type="password"
                placeholder={t('users.newUserPassword')}
                aria-label={t('users.newUserPassword')}
                value={userPassword}
                onChange={(e) => setUserPassword(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') void createUser();
                }}
              />
              <Button
                size="sm"
                onClick={createUser}
                disabled={!userName.trim() || !userPassword}
              >
                {t('users.createUser')}
              </Button>
            </div>
            <div className="flex flex-col gap-1.5">
              <Input
                placeholder={t('users.newBotName')}
                aria-label={t('users.newBotName')}
                value={botName}
                onChange={(e) => setBotName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') void createBot();
                }}
              />
              <Button size="sm" onClick={createBot} disabled={!botName.trim()}>
                {t('users.createBot')}
              </Button>
            </div>
          </div>
        )}
        {users.length === 0 ? (
          <EmptyState>{t('config.personnelEmpty')}</EmptyState>
        ) : (
          <div className="flex-1 overflow-y-auto p-2">
            {users.map((u) => (
              <button
                key={u.id}
                data-testid="user"
                onClick={() => onSelect(u.id)}
                className={cn(
                  'mb-1 w-full cursor-pointer rounded-md px-2.5 py-2 text-left transition-colors',
                  selectedId === u.id ? 'bg-muted' : 'hover:bg-muted/50',
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-sm font-medium text-foreground">
                    <UserName name={u.name} kind={u.kind} />
                  </span>
                  <span className="flex shrink-0 gap-1">
                    {u.is_super_user && <Badge variant="warn">{t('users.admin')}</Badge>}
                    {!u.active && <Badge variant="warn">{t('users.inactive')}</Badge>}
                  </span>
                </div>
                <div className="mt-0.5 text-[11px] text-muted-foreground">
                  #{u.id} · {t(u.isBot ? 'users.kindBot' : 'users.kindHuman')}
                </div>
              </button>
            ))}
          </div>
        )}
      </div>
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
  tools: [],
  max_iterations: 3,
  llm_id: null,
  skills: [],
  mcp: [],
  enabled: true,
});

/** Детали выбранного пользователя. Здесь же настраивается его агент: свой —
 *  сам пользователь, агента бота — админ; админ может выключить любого (и
 *  включить только агента бота). Админ включается/выключает и сам пользователя. */
export const UserDetails = observer(
  ({ user, agent, skills, connections, mcpServers, isAdmin, meId, onChanged }: UserDetailsProps) => {
    const { t } = useTranslation();
    const [busy, setBusy] = useState(false);

    // Настраивать агента может его пользователь (себе) и админ — агенту бота;
    // выключает любой агент его пользователь, а админ — любого, включает
    // админ только агента бота (или своего).
    const canConfigure = (meId !== null && user.id === meId) || (isAdmin && user.isBot);
    const canToggle = agent !== null && (canConfigure || (isAdmin && agent.enabled));
    const showAgent = user.isBot || agent !== null || canConfigure;

    const setActive = async () => {
      try {
        await userApi.setActive(user.id, !user.active);
        onChanged();
      } catch {
        toaster.show({ message: t('users.activeError'), intent: 'danger' });
      }
    };

    const toggleAgent = async () => {
      if (!agent) return;
      try {
        await agentApi.setEnabled(agent.id, !agent.enabled);
        onChanged();
      } catch {
        toaster.show({ message: t('agents.toggleError'), intent: 'danger' });
      }
    };

    const toggleAdmin = async () => {
      if (!agent) return;
      try {
        await agentApi.setAdmin(agent.id, !agent.is_admin);
        onChanged();
      } catch {
        toaster.show({ message: t('agents.adminError'), intent: 'danger' });
      }
    };

    const bindAgent = async () => {
      setBusy(true);
      try {
        await agentApi.create(newBotAgent(user.id));
        toaster.show({ message: t('agents.bound'), intent: 'success' });
        onChanged();
      } catch {
        toaster.show({ message: t('agents.bindError'), intent: 'danger' });
      } finally {
        setBusy(false);
      }
    };

    return (
      <div className="max-w-2xl" data-testid={`user-details-${user.id}`}>
        <div className="mb-4 flex items-center gap-2">
          <h1 className="text-lg font-semibold text-foreground">
            <UserName name={user.name} kind={user.kind} />
          </h1>
          {user.is_super_user && <Badge variant="warn">{t('users.admin')}</Badge>}
          {!user.active && <Badge variant="warn">{t('users.inactive')}</Badge>}
        </div>
        <Card>
          <CardTitle>
            #{user.id} · {t(user.isBot ? 'users.kindBot' : 'users.kindHuman')}
          </CardTitle>
          <CardMeta>{user.name}</CardMeta>
          {isAdmin && (
            <div className="mt-2">
              <Button variant="outline" size="sm" onClick={() => void setActive()}>
                {t(user.active ? 'users.deactivate' : 'users.activate')}
              </Button>
            </div>
          )}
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
                </>
              )}
            </div>
            {agent ? (
              <>
                {(canToggle || isAdmin) && (
                  <div className="mb-2 flex flex-wrap gap-2">
                    {canToggle && (
                      <Button variant="outline" size="sm" onClick={() => void toggleAgent()}>
                        {t(agent.enabled ? 'agents.turnOff' : 'agents.turnOn')}
                      </Button>
                    )}
                    {isAdmin && (
                      <Button variant="outline" size="sm" onClick={() => void toggleAdmin()}>
                        {t(agent.is_admin ? 'agents.removeAdmin' : 'agents.makeAdmin')}
                      </Button>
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
