import { useTranslation } from 'react-i18next';
import { LoadedList } from '@/components/core/LoadedList';
import { Card, CardMeta } from '@/components/ui/card';
import { projectApi, type ProjectHistoryEntry } from '@/models/project';
import { formatDateTime } from '@/utils/dates';
import { useLoad } from '@/utils/useLoad';

/** История проекта: кто, когда и что изменил, последние правки — первыми.
 *  Значений переменных и секретов в ней нет — только имена. */
export const ProjectHistory = ({ projectId }: { projectId: number }) => {
  const { t } = useTranslation();
  const history = useLoad(() => projectApi.history(projectId), [projectId]);

  const labels: Record<ProjectHistoryEntry['action'], string> = {
    created: t('projects.log.created'),
    renamed: t('projects.log.renamed'),
    team_added: t('projects.log.teamAdded'),
    team_removed: t('projects.log.teamRemoved'),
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
      <LoadedList list={history} error={t('projects.historyError')} empty={t('history.noChangesYet')}>
        {(entries) => (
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
      </LoadedList>
    </Card>
  );
};
