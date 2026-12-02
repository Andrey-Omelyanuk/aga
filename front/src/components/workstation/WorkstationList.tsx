import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { EmptyState } from '@/components/ui/tabs';
import { Workstation } from '@/models/workstation';
import { WorkstationCard } from './WorkstationCard';

export interface WorkstationListProps {
  title: string;
  workstations: Workstation[];
  onChanged: () => void;
}

export const WorkstationList = observer((props: WorkstationListProps) => {
  const { t } = useTranslation();
  const { title, workstations, onChanged } = props;

  return (
    <div>
      <h3 className="mb-2 text-sm font-semibold text-foreground">
        {title} ({workstations.length})
      </h3>
      {workstations.length === 0 && <EmptyState>{t('workstations.empty')}</EmptyState>}
      {workstations.map((ws) => (
        <WorkstationCard key={ws.id} ws={ws} onChanged={onChanged} />
      ))}
    </div>
  );
});
