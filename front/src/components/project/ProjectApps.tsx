import { useTranslation } from 'react-i18next';
import { LoadedList } from '@/components/core/LoadedList';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta } from '@/components/ui/card';
import { projectApi } from '@/models/project';
import { useLoad } from '@/utils/useLoad';

/** Опубликованные приложения проекта со ссылками. Публикует и снимает их
 *  агент-админ по просьбе в чате — кнопок здесь нет. */
export const ProjectApps = ({ projectId }: { projectId: number }) => {
  const { t } = useTranslation();
  const apps = useLoad(() => projectApi.apps(projectId), [projectId]);

  return (
    <Card data-testid="project-apps">
      <CardMeta>{t('projects.apps')}</CardMeta>
      <LoadedList list={apps} error={t('projects.appsError')} empty={t('projects.appsEmpty')}>
        {(items) => (
          <ul className="mt-1 space-y-1 text-sm">
            {items.map((app) => (
              <li key={app.name} className="flex flex-wrap items-center gap-2" data-testid="project-app">
                <a className="link break-all" href={app.url} target="_blank" rel="noreferrer">
                  {app.url}
                </a>
                <span className="text-muted-foreground">
                  ws-{app.workstation_id}:{app.port}
                </span>
                {!app.responds && <Badge variant="warn">{t('projects.appSilent')}</Badge>}
              </li>
            ))}
          </ul>
        )}
      </LoadedList>
      <div className="mt-2 text-xs text-muted-foreground">{t('projects.appsHint')}</div>
    </Card>
  );
};
