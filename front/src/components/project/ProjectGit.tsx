import { observer } from 'mobx-react-lite';
import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Input } from '@/components/ui/input';
import { SecretTextarea } from '@/components/ui/secret-textarea';
import { projectApi, type Project, type ProjectBranches } from '@/models/project';
import { formatDateTime } from '@/utils/dates';
import { toaster } from '@/utils/toaster';
import { useAction } from '@/utils/useAction';

export interface ProjectGitProps {
  project: Project;
  /** Заводит git и ведёт внешний репозиторий только админ. */
  canManage: boolean;
  onChanged: () => void;
}

/** Репозиторий проекта в ядре с ветками и внешний репозиторий: адрес, признак
 *  ключа (сам ключ ядро не отдаёт), отправка и подтягивание ветки. */
export const ProjectGit = observer(({ project, canManage, onChanged }: ProjectGitProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [url, setUrl] = useState(project.external_url ?? '');
  const [key, setKey] = useState('');
  const [chosenBranch, setBranch] = useState<string | null>(null);
  const [git, setGit] = useState<ProjectBranches | null>(null);
  const [failed, setFailed] = useState(false);
  const canEdit = canManage && !project.frozen;
  const branch = (chosenBranch ?? git?.default_branch ?? 'main').trim();

  const loadBranches = useCallback(async () => {
    if (!project.has_git) return;
    try {
      setGit(await projectApi.branches(project.id));
      setFailed(false);
    } catch {
      setFailed(true);
    }
  }, [project.id, project.has_git]);

  useEffect(() => {
    void loadBranches();
  }, [loadBranches]);

  const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
    if (await act(action, ok, fail)) {
      onChanged();
      await loadBranches();
    }
  };

  /** `newKey`: не задан — прежний, пусто — удалить. */
  const saveExternal = async (newUrl: string, newKey?: string) => {
    const hadKey = project.has_external_key;
    let keyDropped = false;
    const ok = await act(
      async () => {
        const saved = await projectApi.setExternal(project.id, newUrl, newKey);
        setUrl(saved.external_url ?? '');
        keyDropped = hadKey && newKey === undefined && !saved.has_external_key;
      },
      'projects.externalSaved',
      'projects.externalSaveError',
    );
    if (!ok) return;
    setKey('');
    if (keyDropped) toaster.show({ message: t('projects.keyDropped'), intent: 'primary' });
    onChanged();
  };

  const changed = url.trim() !== (project.external_url ?? '') || key !== '';

  return (
    <div data-testid={`project-git-${project.id}`}>
      <Card>
        <CardMeta>{t('projects.git')}</CardMeta>
        {!project.has_git ? (
          <div className="mt-2 flex flex-wrap items-center gap-2 text-sm">
            <span className="text-muted-foreground">{t('projects.noGit')}</span>
            {canEdit && (
              <Button
                variant="secondary"
                onClick={() =>
                  run(() => projectApi.createGit(project.id), 'projects.gitCreated', 'projects.gitCreateError')
                }
              >
                {t('projects.createGit')}
              </Button>
            )}
          </div>
        ) : (
          <div className="mt-2 space-y-2 text-sm">
            <div>
              <code>{project.git_path}</code>
              <p className="text-xs text-muted-foreground">{t('projects.gitHint')}</p>
            </div>
            {failed ? (
              <div className="text-destructive">{t('projects.branchesError')}</div>
            ) : (
              git && (
                <ul className="space-y-1" aria-label={t('projects.branches')}>
                  {git.branches.length === 0 && (
                    <li className="text-muted-foreground">{t('projects.noBranches')}</li>
                  )}
                  {git.branches.map((b) => (
                    <li key={b.name} data-testid="project-branch">
                      <code>{b.name}</code>{' '}
                      {b.name === git.default_branch && (
                        <Badge variant="info">{t('projects.defaultBranch')}</Badge>
                      )}
                      <span className="text-xs text-muted-foreground">
                        {b.commit} · {b.subject} · {b.author}, {formatDateTime(b.date)}
                      </span>
                    </li>
                  ))}
                </ul>
              )
            )}
          </div>
        )}
      </Card>

      <Card>
        <CardMeta>{t('projects.external')}</CardMeta>
        <div className="mt-2 space-y-2 text-sm">
          <div className="flex flex-wrap items-center gap-2">
            <span className="break-all">{project.external_url ?? '—'}</span>
            {project.has_external_key && <Badge variant="info">{t('projects.keySet')}</Badge>}
            {canEdit && project.has_external_key && (
              <ConfirmButton
                variant="ghost"
                size="sm"
                name={t('projects.externalKey')}
                onConfirm={() => saveExternal(project.external_url ?? '', '')}
              >
                {t('projects.removeKey')}
              </ConfirmButton>
            )}
          </div>
          {canEdit && (
            <div className="space-y-2">
              <Input
                className="w-full"
                aria-label={t('projects.externalUrl')}
                placeholder={t('projects.externalUrl')}
                value={url}
                onChange={(e) => setUrl(e.target.value)}
              />
              <SecretTextarea
                aria-label={t('projects.externalKey')}
                placeholder={project.has_external_key ? t('projects.keyKeep') : t('projects.externalKey')}
                value={key}
                onChange={(e) => setKey(e.target.value)}
              />
              <p className="text-xs text-muted-foreground">{t('projects.keyHint')}</p>
              <Button
                variant="secondary"
                disabled={!changed}
                onClick={() => void saveExternal(url.trim(), key === '' ? undefined : key)}
              >
                {t('common.save')}
              </Button>
            </div>
          )}
          {canManage && project.has_git && project.external_url && (
            <div className="flex flex-wrap items-center gap-2 border-t border-border pt-2">
              {/* Ветки из ядра — подсказкой: подтянуть можно и ту, которой в ядре ещё нет. */}
              <Input
                className="max-w-56"
                aria-label={t('projects.branch')}
                list={`project-branches-${project.id}`}
                value={chosenBranch ?? branch}
                onChange={(e) => setBranch(e.target.value)}
              />
              <datalist id={`project-branches-${project.id}`}>
                {git?.branches.map((b) => <option key={b.name} value={b.name} />)}
              </datalist>
              <Button
                variant="outline"
                disabled={!branch}
                onClick={() => run(() => projectApi.push(project.id, branch), 'projects.pushed', 'projects.pushError')}
              >
                {t('projects.push')}
              </Button>
              {/* Подтягивание меняет проект — у замороженного его нет; отправка — есть. */}
              {!project.frozen && (
                <Button
                  variant="outline"
                  disabled={!branch}
                  onClick={() => run(() => projectApi.pull(project.id, branch), 'projects.pulled', 'projects.pullError')}
                >
                  {t('projects.pull')}
                </Button>
              )}
            </div>
          )}
        </div>
      </Card>
    </div>
  );
});
