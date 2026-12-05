import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { Select } from '@/components/ui/select';
import { DeleteObjectButton } from '@/components/core/inputs';
import { EmptyState } from '@/components/ui/tabs';
import { toaster } from '@/utils/toaster';
import { Project, projectApi, type Team } from '@/models/project';

export interface ProjectListProps {
  projects: Project[];
  teams: Team[];
  onDeleted?: () => void;
  onChanged?: () => void;
  /** Удалять проекты может только админ. */
  canDelete?: boolean;
  /** Сменить команду проекта: админ команды проекта или глобальный админ. */
  canChangeTeam?: (project: Project) => boolean;
}

export const ProjectList = observer((props: ProjectListProps) => {
  const { t } = useTranslation();
  const { projects, teams, onDeleted, onChanged, canDelete = false, canChangeTeam = () => false } = props;

  if (projects.length === 0) {
    return <EmptyState>{t('projects.empty')}</EmptyState>;
  }

  const changeTeam = async (project: Project, teamId: number) => {
    try {
      await projectApi.setTeam(project.id, teamId);
      toaster.show({ message: t('projects.teamChanged'), intent: 'success' });
      onChanged?.();
    } catch {
      toaster.show({ message: t('projects.teamChangeError'), intent: 'danger' });
    }
  };

  return (
    <div>
      {projects.map((p) => {
        const team = teams.find((tm) => tm.id === p.team_id);
        return (
          <Card key={p.id}>
            <CardTitle>{p.git_url}</CardTitle>
            <CardMeta>{t('projects.projectNumber')}{p.id}</CardMeta>
            <div className="mt-1.5 flex items-center gap-2 text-sm">
              <span className="text-muted-foreground">{t('projects.team')}:</span>
              {canChangeTeam(p) ? (
                <Select
                  className="max-w-48"
                  aria-label={t('projects.team')}
                  value={p.team_id != null ? String(p.team_id) : ''}
                  onChange={(e) => e.target.value && void changeTeam(p, Number(e.target.value))}
                >
                  {p.team_id == null && <option value="">—</option>}
                  {teams.map((tm) => (
                    <option key={tm.id} value={String(tm.id)}>
                      {tm.name}
                    </option>
                  ))}
                </Select>
              ) : (
                <Badge variant="info">{team?.name ?? '—'}</Badge>
              )}
            </div>
            {canDelete && (
              <div className="mt-2">
                <DeleteObjectButton obj={p} name={p.git_url} onDeleted={onDeleted} />
              </div>
            )}
          </Card>
        );
      })}
    </div>
  );
});
