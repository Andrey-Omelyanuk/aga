import { observer } from 'mobx-react-lite';
import { Link } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { Workstation } from '@/models/workstation';

export interface SpaceDetailsProps {
  ws: Workstation;
}

/** Детали выбранного space: имя, состояние, команда, описание, файлы и изменения
 *  станции. */
export const SpaceDetails = observer((props: SpaceDetailsProps) => {
  const { ws } = props;
  const { t } = useTranslation();

  return (
    <div className="max-w-2xl" data-testid={`station-details-${ws.id}`}>
      <div className="mb-4 flex items-center gap-2">
        <h1 className="text-lg font-semibold text-foreground">{ws.displayName}</h1>
        <Badge variant={ws.isReady ? 'ok' : 'warn'}>{ws.state}</Badge>
      </div>
      <Card>
        <CardTitle>{ws.handle}</CardTitle>
        <CardMeta>{t('workstations.team')}</CardMeta>
        <p className="mb-3 mt-1.5 text-sm text-foreground">
          {ws.team_name ?? <span className="text-muted-foreground">{t('workstations.noTeam')}</span>}
        </p>
        <CardMeta>{t('workstations.description')}</CardMeta>
        <p className="mt-1.5 whitespace-pre-wrap text-sm text-foreground">
          {ws.description || (
            <span className="text-muted-foreground">{t('workstations.noDescription')}</span>
          )}
        </p>
      </Card>
      <div className="flex items-center gap-3 text-xs">
        <Link to={`/files?space=${ws.id}`} className="link">
          {t('workstations.files')}
        </Link>
        <Link to={`/spaces/${ws.id}/changes`} className="link">
          {t('workstations.changes')}
        </Link>
      </div>
    </div>
  );
});
