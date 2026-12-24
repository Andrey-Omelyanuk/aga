import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { errorText, projectApi, type Project, type Team } from '@/models/project';
import { toaster } from '@/utils/toaster';

export interface ProjectListProps {
  projects: Project[];
  teams: Team[];
  /** Команды, которым можно дать новый проект: те, где состоит автор
   *  (админу — все). */
  createTeams: Team[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onCreated: (id: number) => void;
  className?: string;
}

/** Новый проект: имя и команда — её члены в нём работают. Автор без команды
 *  проект не создаёт, вместо формы — объяснение. */
export const ProjectCreate = ({ teams, onCreated }: { teams: Team[]; onCreated: (id: number) => void }) => {
  const { t } = useTranslation();
  const [name, setName] = useState('');
  const [chosenTeam, setTeam] = useState('');
  const [saving, setSaving] = useState(false);
  const team = teams.length === 1 ? String(teams[0].id) : chosenTeam;
  const ready = !!name.trim() && !!team && !saving;

  const create = async () => {
    if (!ready) return;
    setSaving(true);
    try {
      const project = await projectApi.create(name.trim(), Number(team));
      toaster.show({ message: t('projects.added'), intent: 'success' });
      setName('');
      onCreated(project.id);
    } catch (e) {
      const reason = errorText(e);
      toaster.show({
        message: reason ? `${t('projects.addError')}: ${reason}` : t('projects.addError'),
        intent: 'danger',
      });
    } finally {
      setSaving(false);
    }
  };

  if (teams.length === 0) {
    return <p className="text-xs text-muted-foreground">{t('projects.noTeamToCreate')}</p>;
  }
  return (
    <div className="flex flex-col gap-1.5">
      <Input
        className="w-full flex-none"
        placeholder={t('projects.namePlaceholder')}
        aria-label={t('projects.namePlaceholder')}
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') void create();
        }}
      />
      {teams.length > 1 && (
        <Select
          aria-label={t('projects.newTeam')}
          value={chosenTeam}
          onChange={(e) => setTeam(e.target.value)}
        >
          <option value="">{t('projects.selectTeam')}</option>
          {teams.map((tm) => (
            <option key={tm.id} value={String(tm.id)}>
              {tm.name}
            </option>
          ))}
        </Select>
      )}
      <Button size="sm" onClick={create} disabled={!ready}>
        {t('projects.addProject')}
      </Button>
    </div>
  );
};

/** Список проектов — колонка-сайдбар, как команды: имя, команда и метка
 *  заморозки. Поиск — по имени проекта и команды; здесь же заводят проект. */
export const ProjectList = observer((props: ProjectListProps) => {
  const { t } = useTranslation();
  const { projects, teams, createTeams, selectedId, onSelect, onCreated, className } = props;
  const [query, setQuery] = useState('');

  const teamName = (p: Project) => teams.find((tm) => tm.id === p.team_id)?.name ?? '';
  const q = query.trim().toLowerCase();
  const visible = projects.filter(
    (p) => p.name.toLowerCase().includes(q) || teamName(p).toLowerCase().includes(q),
  );

  return (
    <div
      aria-label={t('navigation.projects')}
      className={cn('flex shrink-0 flex-col border-r border-border bg-background', className)}
    >
      <div className="border-b border-border p-2">
        <ProjectCreate teams={createTeams} onCreated={onCreated} />
      </div>
      <div className="border-b border-border p-2">
        <Input
          className="w-full"
          placeholder={t('projects.searchPlaceholder')}
          aria-label={t('projects.searchPlaceholder')}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>
      {projects.length === 0 ? (
        <EmptyState>{t('projects.empty')}</EmptyState>
      ) : visible.length === 0 ? (
        <EmptyState>{t('projects.notFound')}</EmptyState>
      ) : (
        <div className="flex-1 overflow-y-auto p-2">
          {visible.map((p) => (
            <button
              key={p.id}
              data-testid={`project-row-${p.id}`}
              aria-current={selectedId === p.id ? 'true' : undefined}
              onClick={() => onSelect(p.id)}
              className={cn(
                'mb-1 flex w-full cursor-pointer items-center gap-2 rounded-md px-2.5 py-2 text-left transition-colors',
                selectedId === p.id ? 'bg-muted' : 'hover:bg-muted/50',
              )}
            >
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium text-foreground">{p.name}</span>
                <span className="block truncate text-xs text-muted-foreground">{teamName(p) || '—'}</span>
              </span>
              {p.frozen && <Badge variant="warn">{t('projects.frozen')}</Badge>}
            </button>
          ))}
        </div>
      )}
    </div>
  );
});
