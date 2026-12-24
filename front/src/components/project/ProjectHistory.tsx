import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Card, CardMeta } from '@/components/ui/card';
import { projectApi, type ProjectHistoryEntry } from '@/models/project';
import { formatDateTime } from '@/utils/dates';

/** История проекта: кто, когда и что изменил, последние правки — первыми.
 *  Значений переменных и секретов в ней нет — только имена. */
export const ProjectHistory = ({ projectId }: { projectId: number }) => {
  const { t } = useTranslation();
  const [entries, setEntries] = useState<ProjectHistoryEntry[] | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    projectApi
      .history(projectId)
      .then((list) => alive && setEntries(list))
      .catch(() => alive && setFailed(true));
    return () => {
      alive = false;
    };
  }, [projectId]);

  const labels: Record<ProjectHistoryEntry['action'], string> = {
    created: t('projects.log.created'),
    renamed: t('projects.log.renamed'),
    team: t('projects.log.team'),
    frozen: t('projects.log.frozen'),
    unfrozen: t('projects.log.unfrozen'),
    git_created: t('projects.log.gitCreated'),
    external: t('projects.log.external'),
    pushed: t('projects.log.pushed'),
    pulled: t('projects.log.pulled'),
    variable_set: t('projects.log.variableSet'),
    variable_deleted: t('projects.log.variableDeleted'),
    secret_set: t('projects.log.secretSet'),
    secret_deleted: t('projects.log.secretDeleted'),
    app_published: t('projects.log.appPublished'),
    app_unpublished: t('projects.log.appUnpublished'),
  };

  return (
    <Card data-testid="project-history">
      <CardMeta>{t('projects.tabHistory')}</CardMeta>
      {failed ? (
        <div className="mt-1 text-sm text-destructive">{t('projects.historyError')}</div>
      ) : entries === null ? (
        <div className="mt-1 text-sm text-muted-foreground">{t('history.historyLoading')}</div>
      ) : entries.length === 0 ? (
        <div className="mt-1 text-sm text-muted-foreground">{t('history.noChangesYet')}</div>
      ) : (
        <ol className="mt-1 space-y-0.5 text-sm">
          {entries.map((e) => (
            <li key={e.id} data-testid="project-history-entry">
              <span className="text-muted-foreground">{formatDateTime(e.created_at)}</span> @{e.actor_name}:{' '}
              {labels[e.action]}
              {e.detail && (
                <>
                  {' '}
                  <span className="break-all font-medium">{e.detail}</span>
                </>
              )}
            </li>
          ))}
        </ol>
      )}
    </Card>
  );
};
