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

/** Имя, команды и заморозка. Команды решают, кто работает в проекте, а
 *  заморозка останавливает его целиком. Убрать команду и заморозить — с
 *  подтверждением; последнюю команду не убирают. */
export const ProjectGeneral = observer(({ project, teams, isAdmin, onChanged }: ProjectGeneralProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [newTeam, setNewTeam] = useState('');
  const [removing, setRemoving] = useState<Team | null>(null);
  const [freezing, setFreezing] = useState(false);
  const own = teams.filter((tm) => project.team_ids.includes(tm.id));
  const candidates = teams.filter((tm) => !project.team_ids.includes(tm.id));
  const canEdit = isAdmin && !project.frozen;

  const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
    const done = await act(action, ok, fail);
    if (done) onChanged();
    return done;
  };
  const rename = (name: string) =>
    run(() => projectApi.rename(project.id, name), 'projects.renamed', 'projects.renameError');
  const addTeam = () =>
    void run(
      () => projectApi.addTeam(project.id, Number(newTeam)),
      'projects.teamAdded',
      'projects.teamChangeError',
    ).then((done) => done && setNewTeam(''));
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
        <CardMeta>{t('projects.teams')}</CardMeta>
        <div className="mt-2 space-y-1.5">
          {own.map((tm) => (
            <div key={tm.id} className="flex items-center gap-2 text-sm" data-testid="project-team">
              <Badge variant="info">{tm.name}</Badge>
              {canEdit && own.length > 1 && (
                <Button variant="ghost" size="sm" onClick={() => setRemoving(tm)}>
                  {t('projects.removeTeam')}
                </Button>
              )}
            </div>
          ))}
        </div>
        {canEdit && candidates.length > 0 && (
          <div className="mt-3 flex items-center gap-2">
            <Select
              className="min-w-0 max-w-48"
              aria-label={t('projects.selectTeam')}
              value={newTeam}
              onChange={(e) => setNewTeam(e.target.value)}
            >
              <option value="">{t('projects.selectTeam')}</option>
              {candidates.map((tm) => (
                <option key={tm.id} value={String(tm.id)}>
                  {tm.name}
                </option>
              ))}
            </Select>
            <Button variant="outline" onClick={addTeam} disabled={!newTeam}>
              {t('projects.addTeam')}
            </Button>
          </div>
        )}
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

      {removing && (
        <ConfirmDialog
          title={t('projects.teamRemoveTitle', { team: removing.name })}
          message={t('projects.teamRemoveMessage')}
          confirmLabel={t('projects.removeTeam')}
          onConfirm={() => {
            setRemoving(null);
            void run(
              () => projectApi.removeTeam(project.id, removing.id),
              'projects.teamRemoved',
              'projects.teamChangeError',
            );
          }}
          onCancel={() => setRemoving(null)}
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
