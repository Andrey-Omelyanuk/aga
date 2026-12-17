import { observer } from 'mobx-react-lite';
import { Link } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Card, CardTitle } from '@/components/ui/card';
import { Workstation } from '@/models/workstation';

export interface WorkstationCardProps {
  ws: Workstation;
  onChanged?: () => void;
}

export const WorkstationCard = observer((props: WorkstationCardProps) => {
  const { ws } = props;
  const { t } = useTranslation();

  return (
    <Card key={ws.id} data-testid={`station-${ws.id}`}>
      <CardTitle>
        {ws.handle} «{ws.name}» <Badge variant={ws.isReady ? 'ok' : 'warn'}>{ws.state}</Badge>
      </CardTitle>
      <p className="mt-1.5 whitespace-pre-wrap text-sm text-foreground">
        {ws.description || (
          <span className="text-muted-foreground">{t('workstations.noDescription')}</span>
        )}
      </p>
      <div className="mt-2 flex items-center gap-3 text-xs">
        <Link to={`/files?ws=${ws.id}`} className="link">
          {t('workstations.files')}
        </Link>
        <Link to={`/workstations/${ws.id}/changes`} className="link">
          {t('workstations.changes')}
        </Link>
      </div>
    </Card>
  );
});
