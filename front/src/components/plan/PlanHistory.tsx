import { useTranslation } from 'react-i18next';
import { LoadedList } from '@/components/core/LoadedList';
import { planApi, type Plan, type PlanEntry } from '@/models/plan';
import { formatDateTime } from '@/utils/dates';
import { useLoad } from '@/utils/useLoad';
import { PlanSource } from './PlanSource';

/** История плана, последние правки — первыми: какой агент что сделал, по чьей
 *  просьбе и из какого чата. Перечитывается вместе с планом. */
export const PlanHistory = ({ plan }: { plan: Plan }) => {
  const { t } = useTranslation();
  const history = useLoad(() => planApi.history(plan.id), [plan], { keep: true });

  const labels: Record<PlanEntry['action'], string> = {
    created: t('plans.log.created'),
    item_added: t('plans.log.itemAdded'),
    item_changed: t('plans.log.itemChanged'),
    item_removed: t('plans.log.itemRemoved'),
    item_done: t('plans.log.itemDone'),
    item_undone: t('plans.log.itemUndone'),
    done: t('plans.log.done'),
    cancelled: t('plans.log.cancelled'),
    reopened: t('plans.log.reopened'),
  };

  return (
    <LoadedList list={history} error={t('plans.historyError')} empty={t('history.noChangesYet')}>
      {(entries) => (
        <ol className="mt-2 space-y-2 border-t border-border pt-2 text-xs">
          {entries.map((e) => (
            <li key={e.id} data-testid="plan-history-entry" className="break-words">
              <span className="text-muted-foreground">{formatDateTime(e.created_at)}</span> @{e.actor_name}:{' '}
              {labels[e.action]} {e.detail && <span className="font-medium">{e.detail}</span>}
              <div className="text-muted-foreground">
                {e.asked_by_name === null ? (
                  t('plans.byButton')
                ) : (
                  <>
                    {t('plans.askedBy', { name: e.asked_by_name })},{' '}
                    <PlanSource projectId={plan.project_id} chatId={e.chat_id} messageId={e.message_id}>
                      {e.chat_title || t('chat.untitled')}
                    </PlanSource>
                  </>
                )}
              </div>
            </li>
          ))}
        </ol>
      )}
    </LoadedList>
  );
};
