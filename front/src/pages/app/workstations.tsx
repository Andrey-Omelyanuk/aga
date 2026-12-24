import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { ListWithDetails } from '@/components/core/SideList';
import { EmptyState } from '@/components/ui/tabs';
import { SpaceDetails } from '@/components/workstation/SpaceDetails';
import { WorkstationList } from '@/components/workstation/WorkstationList';
import { Workstation } from '@/models/workstation';
import { useQuery } from '@/utils/mobx';
import { useSelectedId } from '@/utils/useSelectedId';

// Spaces: слева список-сайдбар (без сворачивания), справа — детали выбранного
// space. Станции к проектам не привязаны — что на станции стоит, говорит её
// описание.
const WorkstationsPage = observer(() => {
  const { t } = useTranslation();
  const [workstations] = useQuery(Workstation, { autoupdate: true });
  const [selectedId, setSelectedId] = useSelectedId('/spaces');
  const selected = workstations.items.find((ws) => ws.id === selectedId) ?? null;

  return (
    <Page queries={[workstations]} className="h-full">
      <ListWithDetails
        open={selectedId !== null}
        onBack={() => setSelectedId(null)}
        list={
          <WorkstationList
            title={t('workstations.allWorkstations')}
            workstations={workstations.items}
            selectedId={selectedId}
            onSelect={setSelectedId}
          />
        }
      >
        {selected ? (
          <SpaceDetails ws={selected} />
        ) : (
          <EmptyState>{t('workstations.selectSpace')}</EmptyState>
        )}
      </ListWithDetails>
    </Page>
  );
});

export default WorkstationsPage;
