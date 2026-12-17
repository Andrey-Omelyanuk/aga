import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/tabs';
import { Select } from '@/components/ui/select';
import { UserName } from '@/components/core/UserName';
import { toaster } from '@/utils/toaster';
import { agentApi, type Agent } from '@/models/project';
import type { User } from '@/models/core';

export interface AgentListProps {
  agents: Agent[];
  users: User[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onChanged: () => void;
  /** Глобальный админ: настраивает агентов ботов и выключает любого. */
  isAdmin: boolean;
  /** Текущий пользователь: агента на себе он привязывает и настраивает сам. */
  meId: number | null;
}

const isBotUser = (users: User[], userId: number) =>
  users.some((u) => u.id === userId && u.kind === 'bot');

/** Настраивать агента (привязка, настройки) может тот, за кого агент пишет:
 *  человек — своего; агента бота — глобальный админ. */
export function canConfigure(
  userId: number,
  users: User[],
  isAdmin: boolean,
  meId: number | null,
): boolean {
  return (meId !== null && userId === meId) || (isAdmin && isBotUser(users, userId));
}

/** Выключатель: пользователь агента — в обе стороны; админ выключает любого,
 *  а включает только агента бота (агент человека пишет от его имени). */
export function canToggle(
  agent: Agent,
  users: User[],
  isAdmin: boolean,
  meId: number | null,
): boolean {
  if (canConfigure(agent.user_id, users, isAdmin, meId)) return true;
  return isAdmin && agent.enabled;
}

/** Список агентов: пользователь, за которого отвечает агент (у бота —
 *  значок), включён ли он и коротко — настройки. Привязать агента можно к
 *  себе, а админу — ещё и к боту. Удаления нет — агента выключают. */
export const AgentList = observer((props: AgentListProps) => {
  const { t } = useTranslation();
  const { agents, users, selectedId, onSelect, onChanged, isAdmin, meId } = props;
  const [newUser, setNewUser] = useState('');

  // У пользователя не больше одного агента; привязать — к себе или (админу)
  // к боту.
  const free = users.filter(
    (u) =>
      !agents.some((a) => a.user_id === u.id) && canConfigure(u.id, users, isAdmin, meId),
  );

  const bind = async () => {
    if (!newUser) return;
    try {
      await agentApi.create({
        user_id: Number(newUser),
        description: '',
        tools: [],
        max_iterations: 3,
        llm_id: null,
        skills: [],
        mcp: [],
        enabled: true,
      });
      toaster.show({ message: t('agents.bound'), intent: 'success' });
      setNewUser('');
      onChanged();
    } catch {
      toaster.show({ message: t('agents.bindError'), intent: 'danger' });
    }
  };

  const toggle = async (agent: Agent) => {
    try {
      await agentApi.setEnabled(agent.id, !agent.enabled);
      onChanged();
    } catch {
      toaster.show({ message: t('agents.toggleError'), intent: 'danger' });
    }
  };

  const toggleAdmin = async (agent: Agent) => {
    try {
      await agentApi.setAdmin(agent.id, !agent.is_admin);
      onChanged();
    } catch {
      toaster.show({ message: t('agents.adminError'), intent: 'danger' });
    }
  };

  return (
    <div>
      {free.length > 0 && (
        <div className="mb-4 flex items-center gap-2">
          <Select
            className="w-full"
            aria-label={t('agents.newAgentUser')}
            value={newUser}
            onChange={(e) => setNewUser(e.target.value)}
          >
            <option value="">{t('agents.newAgentUser')}</option>
            {free.map((u) => (
              <option key={u.id} value={String(u.id)}>
                {u.id === meId ? t('agents.forMe', { name: u.name }) : `@${u.name}`}
              </option>
            ))}
          </Select>
          <Button onClick={bind} disabled={!newUser}>
            {t('agents.bind')}
          </Button>
        </div>
      )}

      {agents.length === 0 ? (
        <EmptyState>{t('agents.empty')}</EmptyState>
      ) : (
        agents.map((agent) => (
          <Card
            key={agent.id}
            className={selectedId === agent.id ? 'border-primary' : ''}
            onClick={() => onSelect(agent.id)}
          >
            <CardTitle>
              <UserName
                name={agent.user_name}
                kind={isBotUser(users, agent.user_id) ? 'bot' : 'human'}
                at
              />{' '}
              <Badge variant={agent.enabled ? 'ok' : 'warn'}>
                {t(agent.enabled ? 'agents.on' : 'agents.off')}
              </Badge>
              {agent.is_admin && (
                <Badge variant="warn">{t('agents.adminBadge')}</Badge>
              )}
            </CardTitle>
            {agent.description && <CardMeta>{agent.description}</CardMeta>}
            <CardMeta>
              {t('agents.tools')}: {agent.tools.join(', ') || '—'}
            </CardMeta>
            <CardMeta>
              {t('agents.skills')}: {agent.skills.join(', ') || '—'}
            </CardMeta>
            {(canToggle(agent, users, isAdmin, meId) || isAdmin) && (
              <div className="mt-2 flex gap-2" onClick={(e) => e.stopPropagation()}>
                {canToggle(agent, users, isAdmin, meId) && (
                  <Button variant="outline" size="sm" onClick={() => void toggle(agent)}>
                    {t(agent.enabled ? 'agents.turnOff' : 'agents.turnOn')}
                  </Button>
                )}
                {isAdmin && (
                  <Button variant="outline" size="sm" onClick={() => void toggleAdmin(agent)}>
                    {t(agent.is_admin ? 'agents.removeAdmin' : 'agents.makeAdmin')}
                  </Button>
                )}
              </div>
            )}
          </Card>
        ))
      )}
    </div>
  );
});
