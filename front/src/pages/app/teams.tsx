import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { TeamList } from '@/components/project/TeamList';
import { TeamEditor } from '@/components/project/TeamEditor';
import { Team } from '@/models/project';
import { User } from '@/models/core';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

/** Команды: слева список (члены, проекты), справа — состав выбранной и его
 *  история; создаёт команды и правит состав только глобальный админ. */
const TeamsPage = observer(() => {
  const { t } = useTranslation();
  const [teams] = useQuery(Team, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  const [selectedId, setSelectedId] = useState<number | null>(null);

  const reload = () => {
    teams.shadowLoad();
    users.shadowLoad();
  };

  const selected = teams.items.find((team) => team.id === selectedId) ?? null;

  return (
    <Page queries={[teams, users]}>
      <div className="grid grid-cols-1 gap-3 sm:gap-5 lg:grid-cols-[minmax(0,380px)_1fr]">
        <TeamList
          teams={teams.items}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onChanged={reload}
          canCreate={me.is_admin}
        />
        <div>
          {selected ? (
            <TeamEditor
              key={selected.id}
              team={selected}
              users={users.items}
              canManage={me.is_admin}
              onChanged={reload}
            />
          ) : (
            <div className="p-10 text-muted-foreground">{t('teams.selectTeam')}</div>
          )}
        </div>
      </div>
    </Page>
  );
});

export default TeamsPage;
