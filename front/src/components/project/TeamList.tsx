import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/tabs';
import { Input } from '@/components/ui/input';
import { UserName } from '@/components/core/UserName';
import { toaster } from '@/utils/toaster';
import { teamApi, type Team } from '@/models/project';

export interface TeamListProps {
  teams: Team[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onChanged: () => void;
  /** Создать команду может только глобальный админ (он станет её членом). */
  canCreate: boolean;
}

/** Список команд: члены и проекты каждой. Ролей внутри команды нет. */
export const TeamList = observer((props: TeamListProps) => {
  const { t } = useTranslation();
  const { teams, selectedId, onSelect, onChanged, canCreate } = props;
  const [name, setName] = useState('');

  const create = async () => {
    const trimmed = name.trim();
    if (!trimmed) return;
    try {
      await teamApi.create(trimmed);
      toaster.show({ message: t('teams.created'), intent: 'success' });
      setName('');
      onChanged();
    } catch {
      toaster.show({ message: t('teams.createError'), intent: 'danger' });
    }
  };

  return (
    <div>
      {canCreate && (
        <div className="mb-4 flex items-center gap-2">
          <Input
            placeholder={t('teams.newName')}
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void create();
            }}
          />
          <Button onClick={create}>{t('teams.create')}</Button>
        </div>
      )}

      {teams.length === 0 ? (
        <EmptyState>{t('teams.empty')}</EmptyState>
      ) : (
        teams.map((team) => (
          <Card
            key={team.id}
            className={selectedId === team.id ? 'border-primary' : ''}
            onClick={() => onSelect(team.id)}
          >
            <CardTitle>{team.name}</CardTitle>
            <div className="mt-1.5 flex flex-wrap gap-1">
              {team.members.map((m) => (
                <Badge key={m.user_id} variant="info">
                  <UserName name={m.name} kind={m.kind} at />
                </Badge>
              ))}
            </div>
            {team.projects.length > 0 ? (
              <CardMeta>
                {t('teams.projects')}: {team.projects.map((p) => p.git_url).join(', ')}
              </CardMeta>
            ) : (
              <CardMeta>{t('teams.noProjects')}</CardMeta>
            )}
          </Card>
        ))
      )}
    </div>
  );
});
