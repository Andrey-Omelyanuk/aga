import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/tabs';
import { Input } from '@/components/ui/input';
import { cn } from '@/lib/utils';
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

/** Список команд — колонка-сайдбар, как список Spaces. В строке только имя
 *  команды; состав и проекты — в деталях справа. Админ заводит команду здесь
 *  же. Поиск фильтрует список по участнику или проекту (и имени команды). */
export const TeamList = observer((props: TeamListProps) => {
  const { t } = useTranslation();
  const { teams, selectedId, onSelect, onChanged, canCreate } = props;
  const [name, setName] = useState('');
  const [query, setQuery] = useState('');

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

  const q = query.trim().toLowerCase();
  const visible = q
    ? teams.filter(
        (team) =>
          team.name.toLowerCase().includes(q) ||
          team.members.some((m) => m.name.toLowerCase().includes(q)) ||
          team.projects.some((p) => p.name.toLowerCase().includes(q)),
      )
    : teams;

  return (
    <div
      aria-label={t('navigation.teams')}
      className="flex w-56 shrink-0 flex-col border-r border-border bg-background sm:w-64"
    >
      {canCreate && (
        <div className="border-b border-border p-2">
          <div className="flex flex-col gap-1.5">
            <Input
              placeholder={t('teams.newName')}
              aria-label={t('teams.newName')}
              value={name}
              onChange={(e) => setName(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') void create();
              }}
            />
            <Button size="sm" onClick={create} disabled={!name.trim()}>
              {t('teams.create')}
            </Button>
          </div>
        </div>
      )}

      <div className="border-b border-border p-2">
        <Input
          placeholder={t('teams.searchPlaceholder')}
          aria-label={t('teams.searchPlaceholder')}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>

      {teams.length === 0 ? (
        <EmptyState>{t('teams.empty')}</EmptyState>
      ) : visible.length === 0 ? (
        <EmptyState>{t('teams.notFound')}</EmptyState>
      ) : (
        <div className="flex-1 overflow-y-auto p-2">
          {visible.map((team) => (
            <button
              key={team.id}
              data-testid="team"
              onClick={() => onSelect(team.id)}
              className={cn(
                'mb-1 w-full cursor-pointer rounded-md px-2.5 py-2 text-left transition-colors',
                selectedId === team.id ? 'bg-muted' : 'hover:bg-muted/50',
              )}
            >
              <span className="block truncate text-sm font-medium text-foreground">
                {team.name}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
});
