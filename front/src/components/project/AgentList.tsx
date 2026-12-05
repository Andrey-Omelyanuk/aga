import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/tabs';
import { Select } from '@/components/ui/select';
import { toaster } from '@/utils/toaster';
import { agentApi, type Agent } from '@/models/project';
import type { User } from '@/models/core';

export interface AgentListProps {
  agents: Agent[];
  users: User[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onChanged: () => void;
  /** Глобальный админ: привязывает агентов и включает/выключает любого. */
  isAdmin: boolean;
  /** Текущий пользователь: своего агента он включает и выключает сам. */
  meId: number | null;
}

/** Выключатель агента: пользователь агента или админ. */
export function canToggle(agent: Agent, isAdmin: boolean, meId: number | null): boolean {
  return isAdmin || (meId !== null && agent.user_id === meId);
}

/** Список агентов: пользователь, за которого отвечает агент, включён ли он и
 *  коротко — настройки. Привязать агента к пользователю может только админ. */
export const AgentList = observer((props: AgentListProps) => {
  const { t } = useTranslation();
  const { agents, users, selectedId, onSelect, onChanged, isAdmin, meId } = props;
  const [newUser, setNewUser] = useState('');

  // У пользователя не больше одного агента.
  const free = users.filter((u) => !agents.some((a) => a.user_id === u.id));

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

  return (
    <div>
      {isAdmin && (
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
                @{u.name}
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
              @{agent.user_name}{' '}
              <Badge variant={agent.enabled ? 'ok' : 'warn'}>
                {t(agent.enabled ? 'agents.on' : 'agents.off')}
              </Badge>
            </CardTitle>
            {agent.description && <CardMeta>{agent.description}</CardMeta>}
            <CardMeta>
              {t('agents.tools')}: {agent.tools.join(', ') || '—'}
            </CardMeta>
            <CardMeta>
              {t('agents.skills')}: {agent.skills.join(', ') || '—'}
            </CardMeta>
            {canToggle(agent, isAdmin, meId) && (
              <div className="mt-2" onClick={(e) => e.stopPropagation()}>
                <Button variant="outline" size="sm" onClick={() => void toggle(agent)}>
                  {t(agent.enabled ? 'agents.turnOff' : 'agents.turnOn')}
                </Button>
              </div>
            )}
          </Card>
        ))
      )}
    </div>
  );
});
