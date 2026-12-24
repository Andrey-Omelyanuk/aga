import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Link, useLocation, useParams } from 'react-router-dom';
import { Card, CardTitle } from '@/components/ui/card';
import { Badge } from '@/components/ui/badge';
import { EmptyState } from '@/components/ui/tabs';
import { Diff } from '@/components/core/Diff';
import { formatDateTime } from '@/utils/dates';
import { useLoad } from '@/utils/useLoad';
import { catalogApi, type CapabilityHistoryEntry, type CatalogKind } from '@/models/project';

const ACTION_KEYS: Record<CapabilityHistoryEntry['action'], string> = {
  create: 'actionCreate',
  update: 'actionUpdate',
  rename: 'actionRename',
  delete: 'actionDelete',
};

const KIND_LABEL: Record<CatalogKind, string> = {
  skills: 'Skills',
  shortcuts: 'Shortcuts',
};

/** Дифф содержимого этой записи к предыдущей: предыдущее содержимое берём из
 * соседней записи истории, текущее — снапшот записи. Пусто (null), когда
 * содержимое не менялось или снапшотов нет (старые записи). */
function EntryDiff({ history, index }: { history: CapabilityHistoryEntry[]; index: number }) {
  const prev = index > 0 ? (history[index - 1].content ?? '') : '';
  const next = history[index].content ?? '';
  return <Diff oldText={prev} newText={next} />;
}

const CapabilityHistoryPage = observer(() => {
  const { t } = useTranslation();
  const { id } = useParams<{ id: string }>();
  // Вид записи — из пути (/skills/:id/history, /shortcuts/:id/history).
  const kind = useLocation().pathname.split('/')[1] as CatalogKind;
  const { data: history, failed } = useLoad(() => catalogApi.history(kind, Number(id)), [kind, id]);

  return (
    <div>
      <Link to={`/config/${kind}/${id}`} className="text-xs link">
        ← {KIND_LABEL[kind] ?? kind}
      </Link>
      <Card>
        <CardTitle>{t('history.historyTitle')}</CardTitle>
        {failed ? (
          <EmptyState>{t('history.historyNotFound')}</EmptyState>
        ) : history === null ? (
          <EmptyState>{t('history.historyLoading')}</EmptyState>
        ) : history.length === 0 ? (
          <EmptyState>{t('history.noChangesYet')}</EmptyState>
        ) : (
          <div className="space-y-2">
            {history.map((entry, index) => (
              <div
                key={entry.id}
                data-testid="history-entry"
                className="rounded-md border border-border bg-muted/40 px-3 py-1.5 text-xs text-muted-foreground"
              >
                <div className="flex items-center gap-2">
                  <Badge variant="info">{t(`history.${ACTION_KEYS[entry.action]}`)}</Badge>
                  <span className="font-semibold text-foreground">{entry.actor_name}</span>
                  <span>{formatDateTime(entry.created_at)}</span>
                  {entry.detail && <span>→ {entry.detail}</span>}
                </div>
                <EntryDiff history={history} index={index} />
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  );
});

export default CapabilityHistoryPage;
