import { observer } from 'mobx-react-lite';
import { AxiosError } from 'axios';
import { Link } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { UserName } from '@/components/core/UserName';
import { Workstation } from '@/models/workstation';
import me from '@/services/me';
import { toaster } from '@/utils/toaster';

export interface WorkstationCardProps {
  ws: Workstation;
  onChanged: () => void;
}

export const WorkstationCard = observer((props: WorkstationCardProps) => {
  const { ws, onChanged } = props;
  const { t } = useTranslation();

  // Освобождение — процедура админа: агент застрял и не отпускает станцию.
  // Как и отпускание держателем, снимает держателя и гостей; файлы и
  // описание остаются.
  const onFree = async () => {
    try {
      await ws.action('release', {});
    } catch (e) {
      const status = e instanceof AxiosError ? e.response?.status : undefined;
      toaster.show({
        message:
          status === 403 ? t('workstations.insufficientPermissions') : t('workstations.failedToFree'),
        intent: 'danger',
      });
    }
    onChanged();
  };

  return (
    <Card key={ws.id} data-testid={`station-${ws.id}`}>
      <CardTitle>
        {ws.handle} «{ws.name}» <Badge variant={ws.isReady ? 'ok' : 'warn'}>{ws.state}</Badge>
      </CardTitle>
      <CardMeta>
        {ws.isFree ? (
          t('workstations.free')
        ) : (
          <>
            {t('workstations.holder')}{' '}
            <UserName name={ws.holder_name ?? ''} kind={ws.holder_kind} at />
          </>
        )}
        {ws.project_name && (
          <span data-testid="station-project">
            {' · '}
            {t('workstations.project')} «{ws.project_name}»
          </span>
        )}
      </CardMeta>
      {ws.guests.length > 0 && (
        <ul className="mt-1 text-xs text-muted-foreground">
          {ws.guests.map((g) => (
            <li key={g.user_id}>
              {t('workstations.guest')} <UserName name={g.name} kind={g.kind} at />
            </li>
          ))}
        </ul>
      )}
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
        {me.is_admin && !ws.isFree && (
          <Button variant="outline" size="sm" onClick={onFree}>
            {t('workstations.free_action')}
          </Button>
        )}
      </div>
    </Card>
  );
});
