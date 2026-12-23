import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate, useParams } from 'react-router-dom';
import { Page } from '@/components/core/Page';
import { PROJECT_TABS, ProjectDetails, type ProjectTab } from '@/components/project/ProjectDetails';
import { ProjectList } from '@/components/project/ProjectList';
import { EmptyState } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { Project, Team } from '@/models/project';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

/** Проекты: слева список, справа — настройки выбранного. Проект и вкладка — в
 *  адресе (`/config/projects/:id/:tab`), ссылку можно отдать. На телефоне
 *  видно что-то одно: список либо проект. */
const ProjectsPage = observer(() => {
  const { t } = useTranslation();
  const params = useParams();
  const navigate = useNavigate();
  const { search } = useLocation();
  const [projects] = useQuery(Project, { autoupdate: true });
  const [teams] = useQuery(Team, { autoupdate: true });

  const selectedId = params.id ? Number(params.id) : null;
  const project = projects.items.find((p) => p.id === selectedId);
  const tab = PROJECT_TABS.find((value) => value === params.tab) ?? 'general';
  const open = (id: number | null, nextTab: ProjectTab = 'general') => {
    const path = [id, nextTab === 'general' ? null : nextTab].filter((part) => part !== null);
    navigate({ pathname: ['/config/projects', ...path].join('/'), search });
  };

  const reload = async () => {
    await Promise.all([projects.shadowLoad(), teams.shadowLoad()]);
  };
  const myTeams = teams.items.filter((tm) => tm.hasMember(me.user?.id));

  return (
    <Page queries={[projects, teams]} className="h-full">
      <div className="flex h-full overflow-hidden">
        <ProjectList
          className={cn('w-full md:flex md:w-64', selectedId !== null && 'hidden')}
          projects={projects.items}
          teams={teams.items}
          createTeams={me.is_admin ? teams.items : myTeams}
          selectedId={selectedId}
          // Переходя между проектами, остаёмся на той же вкладке.
          onSelect={(id) => open(id, tab)}
          onCreated={(id) => void reload().then(() => open(id))}
        />
        <div
          className={cn(
            'min-w-0 flex-1 overflow-y-auto p-4 sm:p-6 md:block',
            selectedId === null && 'hidden',
          )}
        >
          {selectedId !== null && (
            <button className="link mb-3 text-sm md:hidden" onClick={() => open(null)}>
              ← {t('common.back')}
            </button>
          )}
          {project ? (
            <ProjectDetails
              key={project.id}
              project={project}
              teams={teams.items}
              tab={tab}
              onTab={(next) => open(project.id, next)}
              onChanged={() => void reload()}
              isAdmin={me.is_admin}
              canWrite={me.is_admin || myTeams.some((tm) => tm.id === project.team_id)}
            />
          ) : (
            <EmptyState>
              {selectedId === null ? t('projects.selectProject') : t('projects.noSuchProject')}
            </EmptyState>
          )}
        </div>
      </div>
    </Page>
  );
});

export default ProjectsPage;
