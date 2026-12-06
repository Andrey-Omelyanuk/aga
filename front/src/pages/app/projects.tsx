import { observer } from 'mobx-react-lite';
import { Page } from '@/components/core/Page';
import { ProjectCreate } from '@/components/project/ProjectCreate';
import { ProjectList } from '@/components/project/ProjectList';
import { Project, Team } from '@/models/project';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

const ProjectsPage = observer(() => {
  const [projects] = useQuery(Project, { autoupdate: true });
  const [teams] = useQuery(Team, { autoupdate: true });
  const reload = () => {
    projects.shadowLoad();
    teams.shadowLoad();
  };
  const myId = me.user?.id;
  // Проект создаётся с командой, где состоит автор (админу — любая).
  const myTeams = me.is_admin ? teams.items : teams.items.filter((tm) => tm.hasMember(myId));
  // Команду проекта меняет только глобальный админ (ролей в команде нет).
  const canChangeTeam = () => me.is_admin;

  return (
    <Page queries={[projects, teams]}>
      <ProjectCreate onCreated={reload} teams={myTeams} />
      <ProjectList
        projects={projects.items}
        teams={teams.items}
        onDeleted={reload}
        onChanged={reload}
        canDelete={me.is_admin}
        canChangeTeam={canChangeTeam}
        canManageGit={me.is_admin}
        canWriteFiles={(p) =>
          me.is_admin || !!teams.items.find((tm) => tm.id === p.team_id)?.hasMember(myId)
        }
      />
    </Page>
  );
});

export default ProjectsPage;
