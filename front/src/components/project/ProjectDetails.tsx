import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { CoreFiles } from '@/components/files/CoreFiles';
import { Badge } from '@/components/ui/badge';
import { Tabs } from '@/components/ui/tabs';
import type { Project, Team } from '@/models/project';
import { ProjectApps } from './ProjectApps';
import { ProjectEnv } from './ProjectEnv';
import { ProjectGeneral } from './ProjectGeneral';
import { ProjectGit } from './ProjectGit';
import { ProjectHistory } from './ProjectHistory';

export const PROJECT_TABS = ['general', 'git', 'env', 'apps', 'files', 'history'] as const;
export type ProjectTab = (typeof PROJECT_TABS)[number];

/** Кода в проекте настроек нет: ни git, ни переменных, ни публикаций. Git остаётся у
 *  того, у кого он был, пока проект описывал кластер. */
const settingsTabs = (hasGit: boolean): ProjectTab[] =>
  hasGit ? ['general', 'git', 'files', 'history'] : ['general', 'files', 'history'];

export interface ProjectDetailsProps {
  project: Project;
  teams: Team[];
  tab: ProjectTab;
  onTab: (tab: ProjectTab) => void;
  onChanged: () => void;
  /** Имя, команда, git, секреты и заморозка — только глобальный админ; ветки и
   *  станции он видит сразу, остальные — в «Технических деталях». */
  isAdmin: boolean;
  /** Переменные и файлы — член любой из команд проекта (и админ). */
  canWrite: boolean;
}

/** Настройки одного проекта по вкладкам. Замороженный проект только читают:
 *  правок нет нигде, кроме разморозки и отправки во внешний репозиторий. */
export const ProjectDetails = observer((props: ProjectDetailsProps) => {
  const { t } = useTranslation();
  const { project, teams, onTab, onChanged, isAdmin, canWrite } = props;
  const tabs = project.is_settings ? settingsTabs(project.has_git) : PROJECT_TABS;
  // Вкладку помнит адрес: в нём могла остаться та, которой у этого проекта нет.
  const tab = tabs.find((value) => value === props.tab) ?? 'general';
  const labels: Record<ProjectTab, string> = {
    general: t('projects.tabGeneral'),
    git: 'Git',
    env: t('projects.env'),
    apps: t('projects.apps'),
    files: t('projects.tabFiles'),
    history: t('projects.tabHistory'),
  };

  return (
    <div className="max-w-3xl" data-testid={`project-${project.id}`}>
      <div className="mb-3 flex items-center gap-2">
        <h1 className="min-w-0 truncate text-lg font-semibold text-foreground">{project.name}</h1>
        {project.frozen && <Badge variant="warn">{t('projects.frozen')}</Badge>}
      </div>
      <div className="no-scrollbar mb-4 overflow-x-auto">
        <Tabs
          tabs={tabs.map((value) => ({ value, label: labels[value] }))}
          value={tab}
          onChange={onTab}
        />
      </div>
      {tab === 'general' && (
        <ProjectGeneral project={project} teams={teams} isAdmin={isAdmin} onChanged={onChanged} />
      )}
      {tab === 'git' && <ProjectGit project={project} canManage={isAdmin} onChanged={onChanged} />}
      {tab === 'env' && (
        <ProjectEnv
          projectId={project.id}
          canSetVariables={canWrite && !project.frozen}
          canSetSecrets={isAdmin && !project.frozen}
          isAdmin={isAdmin}
        />
      )}
      {tab === 'apps' && <ProjectApps projectId={project.id} isAdmin={isAdmin} />}
      {tab === 'files' && (
        <CoreFiles area="project" owner={project.id} canWrite={canWrite && !project.frozen} />
      )}
      {tab === 'history' && <ProjectHistory projectId={project.id} isAdmin={isAdmin} />}
    </div>
  );
});
