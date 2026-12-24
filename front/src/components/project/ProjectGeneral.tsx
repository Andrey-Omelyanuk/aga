import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { NameForm } from '@/components/core/NameForm';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Select } from '@/components/ui/select';
import { projectApi, type Project, type Team } from '@/models/project';
import { useAction } from '@/utils/useAction';

export interface ProjectGeneralProps {
  project: Project;
  teams: Team[];
  /** Правит только глобальный админ, остальные смотрят. */
  isAdmin: boolean;
  onChanged: () => void;
}

/** Имя, команда и заморозка. Команда решает, кто работает в проекте, а
 *  заморозка останавливает его целиком — оба действия с подтверждением. */
export const ProjectGeneral = observer(({ project, teams, isAdmin, onChanged }: ProjectGeneralProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [newTeam, setNewTeam] = useState<Team | null>(null);
  const [freezing, setFreezing] = useState(false);
  const team = teams.find((tm) => tm.id === project.team_id);
  const canEdit = isAdmin && !project.frozen;

  const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
    const done = await act(action, ok, fail);
    if (done) onChanged();
    return done;
  };
  const rename = (name: string) =>
    run(() => projectApi.rename(project.id, name), 'projects.renamed', 'projects.renameError');
  const setFrozen = (frozen: boolean) =>
    run(
      () => projectApi.setFrozen(project.id, frozen),
      frozen ? 'projects.frozenDone' : 'projects.unfrozenDone',
      'projects.freezeError',
    );

  return (
    <>
      <Card>
        <CardMeta>{t('projects.name')}</CardMeta>
        {canEdit ? (
          <div className="mt-2">
            <NameForm
              label={t('projects.name')}
              button={t('projects.rename')}
              current={project.name}
              onSubmit={rename}
            />
          </div>
        ) : (
          <div className="mt-1 text-sm">{project.name}</div>
        )}
      </Card>

      <Card>
        <CardMeta>{t('projects.team')}</CardMeta>
        <div className="mt-2 text-sm">
          {canEdit ? (
            <Select
              className="max-w-72"
              aria-label={t('projects.team')}
              value={project.team_id != null ? String(project.team_id) : ''}
              onChange={(e) => setNewTeam(teams.find((tm) => String(tm.id) === e.target.value) ?? null)}
            >
              {project.team_id == null && <option value="">—</option>}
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
        <p className="mt-2 text-xs text-muted-foreground">{t('projects.teamHint')}</p>
      </Card>

      {isAdmin && (
        <Card className="border-destructive/40">
          <CardMeta>{t('projects.freezing')}</CardMeta>
          <p className="my-2 text-sm">{t('projects.freezeHint')}</p>
          <Button
            variant="outline"
            onClick={() => (project.frozen ? void setFrozen(false) : setFreezing(true))}
          >
            {project.frozen ? t('projects.unfreeze') : t('projects.freeze')}
          </Button>
        </Card>
      )}

      {newTeam && (
        <ConfirmDialog
          title={t('projects.teamConfirmTitle', { team: newTeam.name })}
          message={t('projects.teamConfirm', { from: team?.name ?? '—', to: newTeam.name })}
          confirmLabel={t('projects.teamConfirmAction')}
          onConfirm={() => {
            setNewTeam(null);
            void run(
              () => projectApi.setTeam(project.id, newTeam.id),
              'projects.teamChanged',
              'projects.teamChangeError',
            );
          }}
          onCancel={() => setNewTeam(null)}
        />
      )}
      {freezing && (
        <ConfirmDialog
          title={t('projects.freezeConfirmTitle', { name: project.name })}
          message={t('projects.freezeHint')}
          confirmLabel={t('projects.freeze')}
          onConfirm={() => {
            setFreezing(false);
            void setFrozen(true);
          }}
          onCancel={() => setFreezing(false)}
        />
      )}
    </>
  );
});
