import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { toaster } from '@/utils/toaster';
import { CoreFiles } from '@/components/files/CoreFiles';
import { ProjectEnv } from './ProjectEnv';
import { errorText, Project, projectApi, type Team } from '@/models/project';

export interface ProjectListProps {
  projects: Project[];
  teams: Team[];
  onChanged?: () => void;
  /** Сменить команду проекта: только глобальный админ. */
  canChangeTeam?: (project: Project) => boolean;
  /** Git проекта в ядре и внешний репозиторий ведёт только админ. */
  canManageGit?: boolean;
  /** Загружать файлы проекта: член команды проекта (и глобальный админ). */
  canWriteFiles?: (project: Project) => boolean;
}

/** Раздел карточки проекта — свёрнут, по клику раскрывается. */
const Section = ({ title, children }: { title: string; children: React.ReactNode }) => {
  const [open, setOpen] = useState(false);
  return (
    <div className="mt-1.5 text-sm">
      <button className="link" onClick={() => setOpen((v) => !v)}>
        {open ? '▾' : '▸'} {title}
      </button>
      {open && <div className="mt-1 pl-3">{children}</div>}
    </div>
  );
};

/** Git проекта: репозиторий в ядре (заводит админ) и внешний репозиторий —
 *  адрес, признак ключа (сам ключ ядро не отдаёт), отправка и подтягивание
 *  ветки. Править может только админ, остальным — просмотр. */
const ProjectGit = observer(
  ({ project, canManage, onChanged }: { project: Project; canManage: boolean; onChanged?: () => void }) => {
    const { t } = useTranslation();
    const [url, setUrl] = useState(project.external_url ?? '');
    const [key, setKey] = useState('');
    const [branch, setBranch] = useState('main');

    const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
      try {
        await action();
        toaster.show({ message: t(ok), intent: 'success' });
        onChanged?.();
      } catch (e) {
        const reason = errorText(e);
        toaster.show({ message: reason ? `${t(fail)}: ${reason}` : t(fail), intent: 'danger' });
      }
    };

    return (
      <div className="mt-1.5 space-y-1.5 text-sm" data-testid={`project-git-${project.id}`}>
        <div className="flex items-center gap-2">
          <span className="text-muted-foreground">{t('projects.git')}:</span>
          {project.has_git ? (
            <code>{project.git_path}</code>
          ) : (
            <span className="text-muted-foreground">{t('projects.noGit')}</span>
          )}
          {canManage && !project.frozen && !project.has_git && (
            <Button
              variant="secondary"
              onClick={() => run(() => projectApi.createGit(project.id), 'projects.gitCreated', 'projects.gitCreateError')}
            >
              {t('projects.createGit')}
            </Button>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-muted-foreground">{t('projects.external')}:</span>
          <span>{project.external_url ?? '—'}</span>
          {project.has_external_key && <Badge variant="info">{t('projects.keySet')}</Badge>}
        </div>
        {canManage && !project.frozen && (
          <div className="flex flex-wrap items-center gap-2">
            <Input
              className="max-w-72"
              aria-label={t('projects.externalUrl')}
              placeholder={t('projects.externalUrl')}
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
            <Input
              className="max-w-56"
              type="password"
              aria-label={t('projects.externalKey')}
              placeholder={project.has_external_key ? t('projects.keyKeep') : t('projects.externalKey')}
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
            <Button
              variant="secondary"
              onClick={() =>
                run(
                  () => projectApi.setExternal(project.id, url.trim(), key === '' ? undefined : key),
                  'projects.externalSaved',
                  'projects.externalSaveError',
                ).then(() => setKey(''))
              }
            >
              {t('common.save')}
            </Button>
          </div>
        )}
        {canManage && project.has_git && project.external_url && (
          <div className="flex flex-wrap items-center gap-2">
            <Input
              className="max-w-40"
              aria-label={t('projects.branch')}
              value={branch}
              onChange={(e) => setBranch(e.target.value)}
            />
            <Button
              variant="outline"
              onClick={() => run(() => projectApi.push(project.id, branch.trim()), 'projects.pushed', 'projects.pushError')}
            >
              {t('projects.push')}
            </Button>
            {/* Подтягивание меняет проект — у замороженного его нет; отправка — есть. */}
            {!project.frozen && (
              <Button
                variant="outline"
                onClick={() => run(() => projectApi.pull(project.id, branch.trim()), 'projects.pulled', 'projects.pullError')}
              >
                {t('projects.pull')}
              </Button>
            )}
          </div>
        )}
      </div>
    );
  },
);

export const ProjectList = observer((props: ProjectListProps) => {
  const { t } = useTranslation();
  const {
    projects,
    teams,
    onChanged,
    canChangeTeam = () => false,
    canManageGit = false,
    canWriteFiles = () => false,
  } = props;

  if (projects.length === 0) {
    return <EmptyState>{t('projects.empty')}</EmptyState>;
  }

  const setFrozen = async (project: Project, frozen: boolean) => {
    try {
      await projectApi.setFrozen(project.id, frozen);
      onChanged?.();
    } catch {
      toaster.show({ message: t('projects.freezeError'), intent: 'danger' });
    }
  };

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
          <Card key={p.id} data-testid={`project-${p.id}`}>
            <CardTitle>
              {p.name} {p.frozen && <Badge variant="warn">{t('projects.frozen')}</Badge>}
            </CardTitle>
            <CardMeta>{t('projects.projectNumber')}{p.id}</CardMeta>
            <div className="mt-1.5 flex items-center gap-2 text-sm">
              <span className="text-muted-foreground">{t('projects.team')}:</span>
              {canChangeTeam(p) && !p.frozen ? (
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
            <ProjectGit project={p} canManage={canManageGit} onChanged={onChanged} />
            <Section title={t('files.projectFiles')}>
              <CoreFiles area="project" owner={p.id} canWrite={canWriteFiles(p) && !p.frozen} />
            </Section>
            <Section title={t('projects.env')}>
              <ProjectEnv
                projectId={p.id}
                canSetVariables={canWriteFiles(p) && !p.frozen}
                canSetSecrets={canManageGit && !p.frozen}
              />
            </Section>
            {canManageGit && (
              <div className="mt-2">
                <Button
                  variant="outline"
                  onClick={() => void setFrozen(p, !p.frozen)}
                >
                  {p.frozen ? t('projects.unfreeze') : t('projects.freeze')}
                </Button>
              </div>
            )}
          </Card>
        );
      })}
    </div>
  );
});
