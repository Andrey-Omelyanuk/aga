import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { ListWithDetails } from '@/components/core/SideList';
import { EmptyState } from '@/components/ui/tabs';
import { TeamList } from '@/components/project/TeamList';
import { TeamEditor } from '@/components/project/TeamEditor';
import { Team } from '@/models/project';
import { User } from '@/models/core';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';
import { useSelectedId } from '@/utils/useSelectedId';

/** Команды: слева список-сайдбар (как Spaces) с поиском по участнику/проекту,
 *  справа — состав выбранной, проекты и история; создаёт команды и правит
 *  состав только глобальный админ. */
const TeamsPage = observer(() => {
  const { t } = useTranslation();
  const [teams] = useQuery(Team, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  const [selectedId, setSelectedId] = useSelectedId('/config/teams');

  const reload = () => {
    teams.shadowLoad();
    users.shadowLoad();
  };

  const selected = teams.items.find((team) => team.id === selectedId) ?? null;

  return (
    <Page queries={[teams, users]} className="h-full">
      <ListWithDetails
        open={selectedId !== null}
        onBack={() => setSelectedId(null)}
        list={
          <TeamList
            teams={teams.items}
            selectedId={selectedId}
            onSelect={setSelectedId}
            onChanged={reload}
            canCreate={me.is_admin}
          />
        }
      >
        {selected ? (
          <TeamEditor
            key={selected.id}
            team={selected}
            users={users.items}
            canManage={me.is_admin}
            onChanged={reload}
          />
        ) : (
          <EmptyState>{t('teams.selectTeam')}</EmptyState>
        )}
      </ListWithDetails>
    </Page>
  );
});

export default TeamsPage;
