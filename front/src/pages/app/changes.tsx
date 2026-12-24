import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Link, useParams } from 'react-router-dom';
import { UnifiedDiff } from '@/components/core/Diff';
import { Card, CardTitle } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { EmptyState } from '@/components/ui/tabs';
import { loadChanges } from '@/models/workstation';
import { useLoad } from '@/utils/useLoad';

const ChangesPage = observer(() => {
  const { t } = useTranslation();
  const { id } = useParams<{ id: string }>();
  const wsId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  const { data: summary, failed } = useLoad(
    async () => (wsId === null ? Promise.reject(new Error('no station')) : loadChanges(wsId)),
    [wsId],
  );

  return (
    <div>
      <Link to={`/spaces/${id}`} className="text-xs link">
        ← {t('navigation.spaces')}
      </Link>
      <Card>
        <CardTitle>
          {t('workstations.changes')} <Badge variant="info">#{wsId ?? '—'}</Badge>
        </CardTitle>
        {failed ? (
          <EmptyState>{t('workstations.changesFailed')}</EmptyState>
        ) : summary === null ? (
          <EmptyState>{t('common.loading')}</EmptyState>
        ) : !summary.changed ? (
          <EmptyState>{t('workstations.noChanges')}</EmptyState>
        ) : (
          <div>
            {summary.base && (
              <p className="mb-2 text-xs text-muted-foreground">
                {t('workstations.comparedWith', { base: summary.base })}
              </p>
            )}
            <UnifiedDiff diff={summary.diff} />
          </div>
        )}
      </Card>
    </div>
  );
});

export default ChangesPage;