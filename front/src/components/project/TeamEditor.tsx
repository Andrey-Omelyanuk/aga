import { observer } from 'mobx-react-lite';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { UserName } from '@/components/core/UserName';
import { toaster } from '@/utils/toaster';
import { formatDateTime } from '@/utils/dates';
import { teamApi, type Team, type TeamHistoryEntry } from '@/models/project';
import type { User } from '@/models/core';

export interface TeamEditorProps {
  team: Team;
  /** Пользователи aga (люди из SSO и боты): кандидаты в команду. */
  users: User[];
  /** Править состав может только глобальный админ. */
  canManage: boolean;
  onChanged: () => void;
  /** История состава; по умолчанию — из API (тесты и Storybook подставляют). */
  loadHistory?: (teamId: number) => Promise<TeamHistoryEntry[]>;
}

/** Состав команды (только членство, ролей нет), проекты команды и история
 *  состава: кто, когда и кого добавил или убрал. Добавляет и убирает людей
 *  глобальный админ, остальные смотрят. */
export const TeamEditor = observer((props: TeamEditorProps) => {
  const { t } = useTranslation();
  const { team, users, canManage, onChanged, loadHistory = teamApi.history } = props;
/** Поле названия команды в деталях: правит только глобальный админ. */
  const [name, setName] = useState(team.name);
  const [newUser, setNewUser] = useState('');
  const [history, setHistory] = useState<TeamHistoryEntry[] | null>(null);
  const [savingName, setSavingName] = useState(false);
  // Состав в истории меняется вместе с составом команды — перечитываем.
  const membersKey = team.members.map((m) => m.user_id).join(',');

  useEffect(() => {
    let alive = true;
    loadHistory(team.id)
      .then((entries) => alive && setHistory(entries))
      .catch(() => alive && setHistory([]));
    return () => {
      alive = false;
    };
  }, [team.id, membersKey, loadHistory]);

  const candidates = users.filter((u) => !team.hasMember(u.id));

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
    void run(() => teamApi.addMember(team.id, Number(newUser)), 'teams.memberAdded').then(() =>
      setNewUser(''),
    );
  };

  const saveName = async () => {
    const trimmed = name.trim();
    if (!trimmed || trimmed === team.name) return;
    setSavingName(true);
    try {
      await teamApi.rename(team.id, trimmed);
      setName(trimmed);
      toaster.show({ message: t('teams.renamed'), intent: 'success' });
      onChanged();
    } catch {
      toaster.show({ message: t('teams.renameError'), intent: 'danger' });
    } finally {
      setSavingName(false);
    }
  };

  return (
    <div className="max-w-2xl space-y-2.5" data-testid={`team-details-${team.id}`}>
      {canManage ? (
        <div className="mb-4 flex items-center gap-2">
          <Input
            className="max-w-72"
            aria-label={t('teams.name')}
            placeholder={t('teams.name')}
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void saveName();
            }}
          />
          <Button
            variant="outline"
            size="sm"
            onClick={() => void saveName()}
            disabled={savingName || !name.trim() || name.trim() === team.name}
          >
            {t('teams.saveName')}
          </Button>
        </div>
      ) : (
        <h1 className="text-lg font-semibold text-foreground">{team.name}</h1>
      )}
      <Card>
        <CardMeta>{t('teams.members')}</CardMeta>
        <div className="mt-2 space-y-1.5">
          {team.members.map((m) => (
            <div key={m.user_id} className="flex items-center gap-2 text-sm" data-testid="team-member">
              <UserName className="w-40 truncate" name={m.name} kind={m.kind} at />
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
              <li key={p.id}>{p.name}</li>
            ))}
          </ul>
        )}
      </Card>
      <Card data-testid="team-history">
        <CardMeta>{t('teams.history')}</CardMeta>
        {history === null ? (
          <div className="text-sm text-muted-foreground">{t('history.historyLoading')}</div>
        ) : history.length === 0 ? (
          <div className="text-sm text-muted-foreground">{t('history.noChangesYet')}</div>
        ) : (
          <ol className="mt-1 space-y-0.5 text-sm">
            {history.map((e) => (
              <li key={e.id} data-testid="team-history-entry">
                <span className="text-muted-foreground">{formatDateTime(e.created_at)}</span> @
                {e.actor_name} {t(e.action === 'added' ? 'teams.historyAdded' : 'teams.historyRemoved')} @
                {e.user_name}
              </li>
            ))}
          </ol>
        )}
      </Card>
    </div>
  );
});
