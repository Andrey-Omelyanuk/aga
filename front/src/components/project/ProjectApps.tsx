import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta } from '@/components/ui/card';
import { projectApi, type ProjectApp } from '@/models/project';

/** Опубликованные приложения проекта со ссылками. Публикует и снимает их
 *  агент-админ по просьбе в чате — кнопок здесь нет. */
export const ProjectApps = ({ projectId }: { projectId: number }) => {
  const { t } = useTranslation();
  const [apps, setApps] = useState<ProjectApp[] | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let alive = true;
    projectApi
      .apps(projectId)
      .then((list) => alive && setApps(list))
      .catch(() => alive && setFailed(true));
    return () => {
      alive = false;
    };
  }, [projectId]);

  return (
    <Card data-testid="project-apps">
      <CardMeta>{t('projects.apps')}</CardMeta>
      {failed ? (
        <div className="mt-1 text-sm text-destructive">{t('projects.appsError')}</div>
      ) : apps === null ? (
        <div className="mt-1 text-sm text-muted-foreground">{t('projects.appsLoading')}</div>
      ) : apps.length === 0 ? (
        <div className="mt-1 text-sm text-muted-foreground">{t('projects.appsEmpty')}</div>
      ) : (
        <ul className="mt-1 space-y-1 text-sm">
          {apps.map((app) => (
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
      <div className="mt-2 text-xs text-muted-foreground">{t('projects.appsHint')}</div>
    </Card>
  );
};
