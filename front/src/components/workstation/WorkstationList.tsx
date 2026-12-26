import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { SideList, SideTitle } from '@/components/core/SideList';
import { Badge } from '@/components/ui/badge';
import { Workstation } from '@/models/workstation';

export interface WorkstationListProps {
  title: string;
  workstations: Workstation[];
  selectedId: number | null;
  onSelect: (id: number) => void;
}

/** Список станций (Spaces) — колонка-сайдбар без сворачивания. */
export const WorkstationList = observer((props: WorkstationListProps) => {
  const { t } = useTranslation();
  const { title, workstations, selectedId, onSelect } = props;

  return (
    <SideList
      label={title}
      className="md:w-60"
      items={workstations}
      selectedId={selectedId}
      onSelect={onSelect}
      testId={(ws) => `station-${ws.id}`}
      empty={t('workstations.empty')}
    >
      {(ws) => (
        <>
          <div className="flex items-center justify-between gap-2">
            <SideTitle>{ws.displayName}</SideTitle>
            <Badge variant={ws.isReady ? 'ok' : 'warn'}>{ws.state}</Badge>
          </div>
          <div className="mt-0.5 flex justify-between gap-2 text-[11px] text-muted-foreground">
            <span className="shrink-0">{ws.handle}</span>
            <span className="truncate">{ws.team_name ?? t('workstations.noTeam')}</span>
          </div>
        </>
      )}
    </SideList>
  );
});
