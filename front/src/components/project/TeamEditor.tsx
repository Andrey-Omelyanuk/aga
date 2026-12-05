import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Select } from '@/components/ui/select';
import { toaster } from '@/utils/toaster';
import { teamApi, type Team, type TeamRole } from '@/models/project';
import type { User } from '@/models/core';

export interface TeamEditorProps {
  team: Team;
  /** Пользователи aga (из SSO): кандидаты в команду. */
  users: User[];
  /** Править состав может админ команды или глобальный админ. */
  canManage: boolean;
  onChanged: () => void;
}

const ROLES: TeamRole[] = ['admin', 'member'];

/** Состав команды: члены с ролями, проекты команды. Админ команды добавляет
 *  и убирает людей и меняет роли; последнего админа ядро не даст убрать. */
export const TeamEditor = observer((props: TeamEditorProps) => {
  const { t } = useTranslation();
  const { team, users, canManage, onChanged } = props;
  const [newUser, setNewUser] = useState('');
  const [newRole, setNewRole] = useState<TeamRole>('member');

  const candidates = users.filter((u) => team.roleOf(u.id) === null);

  const run = async (action: () => Promise<unknown>, ok: string) => {
    try {
      await action();
      toaster.show({ message: t(ok), intent: 'success' });
      onChanged();
    } catch {
      toaster.show({ message: t('teams.changeError'), intent: 'danger' });
    }
  };

  const add = () => {
    if (!newUser) return;
    void run(() => teamApi.addMember(team.id, Number(newUser), newRole), 'teams.memberAdded').then(
      () => setNewUser(''),
    );
  };

  return (
    <div className="space-y-2.5">
      <Card>
        <CardTitle>{team.name}</CardTitle>
        <CardMeta>{t('teams.members')}</CardMeta>
        <div className="mt-2 space-y-1.5">
          {team.members.map((m) => (
            <div key={m.user_id} className="flex items-center gap-2 text-sm" data-testid="team-member">
              <span className="w-40 truncate">@{m.name}</span>
              {canManage ? (
                <Select
                  className="max-w-36"
                  aria-label={t('teams.roleOf', { name: m.name })}
                  value={m.role}
                  onChange={(e) =>
                    void run(
                      () => teamApi.setRole(team.id, m.user_id, e.target.value as TeamRole),
                      'teams.roleChanged',
                    )
                  }
                >
                  {ROLES.map((r) => (
                    <option key={r} value={r}>
                      {t(`teams.role.${r}`)}
                    </option>
                  ))}
                </Select>
              ) : (
                <Badge variant={m.role === 'admin' ? 'warn' : 'info'}>{t(`teams.role.${m.role}`)}</Badge>
              )}
              {canManage && (
                <ConfirmButton
                  variant="ghost"
                  size="sm"
                  name={m.name}
                  onConfirm={() => run(() => teamApi.removeMember(team.id, m.user_id), 'teams.memberRemoved')}
                >
                  {t('teams.removeMember')}
                </ConfirmButton>
              )}
            </div>
          ))}
        </div>
        {canManage && (
          <div className="mt-3 flex items-center gap-2">
            <Select
              className="max-w-48"
              aria-label={t('teams.newMember')}
              value={newUser}
              onChange={(e) => setNewUser(e.target.value)}
            >
              <option value="">{t('teams.newMember')}</option>
              {candidates.map((u) => (
                <option key={u.id} value={String(u.id)}>
                  @{u.name}
                </option>
              ))}
            </Select>
            <Select
              className="max-w-36"
              aria-label={t('teams.newMemberRole')}
              value={newRole}
              onChange={(e) => setNewRole(e.target.value as TeamRole)}
            >
              {ROLES.map((r) => (
                <option key={r} value={r}>
                  {t(`teams.role.${r}`)}
                </option>
              ))}
            </Select>
            <Button variant="outline" onClick={add} disabled={!newUser}>
              {t('teams.addMember')}
            </Button>
          </div>
        )}
      </Card>
      <Card>
        <CardMeta>{t('teams.projects')}</CardMeta>
        {team.projects.length === 0 ? (
          <div className="text-sm text-muted-foreground">{t('teams.noProjects')}</div>
        ) : (
          <ul className="mt-1 space-y-0.5 text-sm">
            {team.projects.map((p) => (
              <li key={p.id}>{p.git_url}</li>
            ))}
          </ul>
        )}
      </Card>
    </div>
  );
});
