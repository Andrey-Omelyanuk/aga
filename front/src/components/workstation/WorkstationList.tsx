import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { EmptyState } from '@/components/ui/tabs';
import { Workstation } from '@/models/workstation';
import { cn } from '@/lib/utils';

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
    <div
      aria-label={title}
      className="flex w-52 shrink-0 flex-col border-r border-border bg-background sm:w-60"
    >
      {workstations.length === 0 ? (
        <EmptyState>{t('workstations.empty')}</EmptyState>
      ) : (
        <div className="flex-1 overflow-y-auto p-2">
          {workstations.map((ws) => (
            <button
              key={ws.id}
              data-testid={`station-${ws.id}`}
              onClick={() => onSelect(ws.id)}
              className={cn(
                'mb-1 w-full cursor-pointer rounded-md px-2.5 py-2 text-left transition-colors',
                selectedId === ws.id ? 'bg-muted' : 'hover:bg-muted/50',
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <span className="truncate text-sm font-medium text-foreground">{ws.displayName}</span>
                <Badge variant={ws.isReady ? 'ok' : 'warn'}>{ws.state}</Badge>
              </div>
              <div className="mt-0.5 text-[11px] text-muted-foreground">{ws.handle}</div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
});
