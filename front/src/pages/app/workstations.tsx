import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { WorkstationList } from '@/components/workstation/WorkstationList';
import { Workstation } from '@/models/workstation';
import { useQuery } from '@/utils/mobx';

// Один список станций: станции к проектам не привязаны — их занимают агенты
// под дело, а что на станции стоит, говорит её описание.
const WorkstationsPage = observer(() => {
  const { t } = useTranslation();
  const [workstations] = useQuery(Workstation, { autoupdate: true });
  const reload = () => workstations.shadowLoad();

  return (
    <Page queries={[workstations]}>
      <WorkstationList
        title={t('workstations.allWorkstations')}
        workstations={workstations.items}
        onChanged={reload}
      />
    </Page>
  );
});

export default WorkstationsPage;
