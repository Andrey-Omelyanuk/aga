import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { NameForm } from '@/components/core/NameForm';
import { SideList, SideSection, SideTitle } from '@/components/core/SideList';
import { Input } from '@/components/ui/input';
import { useAction } from '@/utils/useAction';
import { teamApi, type Team } from '@/models/project';

export interface TeamListProps {
  teams: Team[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  onChanged: () => void;
  /** Создать команду может только глобальный админ (он станет её членом). */
  canCreate: boolean;
}

/** Список команд — колонка-сайдбар, как список Spaces. В строке только имя
 *  команды; состав и проекты — в деталях справа. Админ заводит команду здесь
 *  же. Поиск фильтрует список по участнику или проекту (и имени команды). */
export const TeamList = observer((props: TeamListProps) => {
  const { t } = useTranslation();
  const { teams, selectedId, onSelect, onChanged, canCreate } = props;
  const { act } = useAction();
  const [query, setQuery] = useState('');

  const create = async (name: string) => {
    const done = await act(() => teamApi.create(name), 'teams.created', 'teams.createError');
    if (done) onChanged();
    return done;
  };

  const q = query.trim().toLowerCase();
  const visible = q
    ? teams.filter(
        (team) =>
          team.name.toLowerCase().includes(q) ||
          team.members.some((m) => m.name.toLowerCase().includes(q)) ||
          team.projects.some((p) => p.name.toLowerCase().includes(q)),
      )
    : teams;

  return (
    <SideList
      label={t('navigation.teams')}
      items={visible}
      selectedId={selectedId}
      onSelect={onSelect}
      testId={() => 'team'}
      empty={t(teams.length === 0 ? 'teams.empty' : 'teams.notFound')}
      header={
        <>
          {canCreate && (
            <SideSection>
              <NameForm label={t('teams.newName')} button={t('teams.create')} onSubmit={create} />
            </SideSection>
          )}
          <SideSection>
            <Input
              className="w-full"
              placeholder={t('teams.searchPlaceholder')}
              aria-label={t('teams.searchPlaceholder')}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </SideSection>
        </>
      }
    >
      {(team) => <SideTitle>{team.name}</SideTitle>}
    </SideList>
  );
});
