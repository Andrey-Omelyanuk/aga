import { observer } from 'mobx-react-lite';
import { Link, useParams } from 'react-router-dom';
import { UnifiedDiff } from '@/components/core/Diff';
import { Card, CardTitle } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { EmptyState } from '@/components/ui/tabs';
import { loadChanges } from '@/models/workstation';
import { useLoad } from '@/utils/useLoad';

const ChangesPage = observer(() => {
  const { id } = useParams<{ id: string }>();
  const wsId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  const { data: summary, failed } = useLoad(
    async () => (wsId === null ? Promise.reject(new Error('no station')) : loadChanges(wsId)),
    [wsId],
  );

  return (
    <div>
      <Link to="/chat" className="text-xs link">
        ← Сессии
      </Link>
      <Card>
        <CardTitle>
          Изменения <Badge variant="info">#{wsId ?? '—'}</Badge>
        </CardTitle>
        {failed ? (
          <EmptyState>Не удалось получить изменения</EmptyState>
        ) : summary === null ? (
          <EmptyState>Загрузка…</EmptyState>
        ) : !summary.changed ? (
          <EmptyState>Изменений нет</EmptyState>
        ) : (
          <div>
            {summary.base && (
              <p className="mb-2 text-xs text-muted-foreground">Сравнение с {summary.base}</p>
            )}
            <UnifiedDiff diff={summary.diff} />
          </div>
        )}
      </Card>
    </div>
  );
});

export default ChangesPage;