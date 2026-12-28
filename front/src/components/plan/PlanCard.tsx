import { Circle, CircleCheck } from 'lucide-react';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { cn } from '@/lib/utils';
import { planApi, type Plan, type PlanItem } from '@/models/plan';
import { formatDateTime, formatShort } from '@/utils/dates';
import { useAction } from '@/utils/useAction';
import { PlanHistory } from './PlanHistory';
import { PlanSource } from './PlanSource';

export interface PlanCardProps {
  plan: Plan;
  /** На странице всех планов — чей план; в чате проект и так виден. */
  projectName?: string;
  onChanged: () => void;
}

/** План: пункты, сколько из них сделано, история. Отметки — не галочки: ведёт
 *  план агент, а человек может только отменить его. */
export const PlanCard = ({ plan, projectName, onChanged }: PlanCardProps) => {
  const { t } = useTranslation();
  const { act, busy } = useAction(onChanged);
  const [showHistory, setShowHistory] = useState(false);

  const total = plan.items.length;
  const done = plan.items.filter((item) => item.done).length;
  const state = {
    open: { label: t('plans.stateOpen'), variant: 'info' },
    done: { label: t('plans.stateDone'), variant: 'ok' },
    cancelled: { label: t('plans.stateCancelled'), variant: 'secondary' },
  } as const;

  return (
    <Card data-testid="plan">
      <div className="flex items-start gap-2">
        <h3 className="min-w-0 flex-1 break-words text-sm font-semibold">{plan.title}</h3>
        <Badge variant={state[plan.state].variant} className="mr-0 shrink-0">
          {state[plan.state].label}
        </Badge>
      </div>
      <CardMeta className="mt-1">
        {[
          projectName,
          t('plans.progress', { done, total }),
          plan.cancelled_by && t('plans.cancelledBy', { name: plan.cancelled_by }),
        ]
          .filter(Boolean)
          .join(' · ')}
      </CardMeta>
      <div aria-hidden className="mt-2 h-1 overflow-hidden rounded-full bg-muted">
        <div className="h-full bg-primary" style={{ width: `${total ? (done / total) * 100 : 0}%` }} />
      </div>
      <ul className="mt-3 space-y-2.5">
        {plan.items.map((item) => (
          <Item key={item.id} item={item} projectId={plan.project_id} />
        ))}
      </ul>
      <div className="mt-3 flex items-center justify-between gap-2">
        <Button
          variant="ghost"
          size="sm"
          className="-ml-2 px-2"
          aria-expanded={showHistory}
          onClick={() => setShowHistory(!showHistory)}
        >
          {t('plans.history')}
        </Button>
        {plan.can_cancel && (
          <ConfirmButton
            variant="outline"
            size="sm"
            disabled={busy}
            dialogTitle={t('plans.cancelConfirmTitle')}
            dialogMessage={t('plans.cancelConfirmMessage', { title: plan.title })}
            confirmLabel={t('plans.cancel')}
            dismissLabel={t('plans.keep')}
            onConfirm={() => act(() => planApi.cancel(plan.id), null, 'plans.cancelFailed')}
          >
            {t('plans.cancel')}
          </ConfirmButton>
        )}
      </div>
      {showHistory && <PlanHistory plan={plan} />}
    </Card>
  );
};

function Item({ item, projectId }: { item: PlanItem; projectId: number }) {
  const { t } = useTranslation();
  const Mark = item.done ? CircleCheck : Circle;
  return (
    <li data-testid="plan-item" className="grid grid-cols-[1rem_minmax(0,1fr)] gap-x-2">
      <Mark
        role="img"
        aria-label={item.done ? t('plans.itemDone') : t('plans.itemNotDone')}
        className={cn('mt-0.5 h-4 w-4', item.done ? 'text-primary' : 'text-muted-foreground')}
      />
      <div className="min-w-0">
        <p className={cn('break-words text-sm', item.done && 'text-muted-foreground')}>{item.text}</p>
        <p className="text-xs text-muted-foreground">
          {item.asked_by_name},{' '}
          <time dateTime={item.asked_at} title={formatDateTime(item.asked_at)}>
            {formatShort(item.asked_at)}
          </time>
          ,{' '}
          <PlanSource projectId={projectId} chatId={item.chat_id} messageId={item.message_id}>
            {t('plans.toMessage')}
          </PlanSource>
        </p>
      </div>
    </li>
  );
}
