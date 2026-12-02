import { observer } from 'mobx-react-lite';
import { useEffect, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { Card, CardTitle } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { EmptyState } from '@/components/ui/tabs';
import { loadChanges, type ChangesSummary } from '@/models/workstation';
import { cn } from '@/lib/utils';

export type { ChangesSummary };

/** Строчный рендер unified-диффа git: мета (заголовки файлов) серым,
 * `@@`-хунки заголовками, добавленное зелёным, удалённое красным. */
function DiffLines({ diff }: { diff: string }) {
  const lines = diff.split('\n');
  return (
    <pre className="overflow-x-auto rounded-md border border-border bg-muted/40 text-xs leading-relaxed">
      {lines.map((line, i) => {
        let cls = 'text-foreground';
        if (
          line.startsWith('diff --git ') ||
          line.startsWith('index ') ||
          line.startsWith('--- ') ||
          line.startsWith('+++ ') ||
          line.startsWith('new file mode') ||
          line.startsWith('deleted file mode') ||
          line.startsWith('Binary files')
        ) {
          cls = 'text-muted-foreground';
        } else if (line.startsWith('@@')) {
          cls = 'bg-muted font-semibold text-muted-foreground';
        } else if (line.startsWith('+')) {
          cls = 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400';
        } else if (line.startsWith('-')) {
          cls = 'bg-red-500/10 text-destructive dark:text-red-400';
        }
        return (
          <div key={i} className={cn('whitespace-pre px-3', cls)}>
            {line || ' '}
          </div>
        );
      })}
    </pre>
  );
}

const ChangesPage = observer(() => {
  const { id } = useParams<{ id: string }>();
  const wsId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  const [summary, setSummary] = useState<ChangesSummary | null>(null);
  const [error, setError] = useState(false);

  useEffect(() => {
    if (wsId === null) return;
    setSummary(null);
    setError(false);
    // Ответ по прежней станции (переключились во время загрузки) не показываем.
    let cancelled = false;
    loadChanges(wsId)
      .then((data) => {
        if (!cancelled) setSummary(data);
      })
      .catch(() => {
        if (!cancelled) setError(true);
      });
    return () => {
      cancelled = true;
    };
  }, [wsId]);

  return (
    <div>
      <Link to="/chat" className="text-xs link">
        ← Сессии
      </Link>
      <Card>
        <CardTitle>
          Изменения <Badge variant="info">#{wsId ?? '—'}</Badge>
        </CardTitle>
        {error ? (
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
            <DiffLines diff={summary.diff} />
          </div>
        )}
      </Card>
    </div>
  );
});

export default ChangesPage;