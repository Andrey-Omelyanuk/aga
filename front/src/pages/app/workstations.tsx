import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { EmptyState } from '@/components/ui/tabs';
import { SpaceDetails } from '@/components/workstation/SpaceDetails';
import { WorkstationList } from '@/components/workstation/WorkstationList';
import { Workstation } from '@/models/workstation';
import { useQuery } from '@/utils/mobx';

// Spaces: слева список-сайдбар (без сворачивания), справа — детали выбранного
// space. Станции к проектам не привязаны — что на станции стоит, говорит её
// описание.
const WorkstationsPage = observer(() => {
  const { t } = useTranslation();
  const [workstations] = useQuery(Workstation, { autoupdate: true });
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const selected = workstations.items.find((ws) => ws.id === selectedId) ?? null;

  return (
    <Page queries={[workstations]} className="h-full">
      <div className="flex h-full overflow-hidden">
        <WorkstationList
          title={t('workstations.allWorkstations')}
          workstations={workstations.items}
          selectedId={selectedId}
          onSelect={setSelectedId}
        />
        <div className="min-w-0 flex-1 overflow-y-auto p-4 sm:p-6">
          {selected ? (
            <SpaceDetails ws={selected} />
          ) : (
            <EmptyState>{t('workstations.selectSpace')}</EmptyState>
          )}
        </div>
      </div>
    </Page>
  );
});

export default WorkstationsPage;
