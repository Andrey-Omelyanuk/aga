import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { scheduleApi, type ScheduledTask, type TaskBlocked } from '@/models/chat';
import { formatDateTime, formatMoment } from '@/utils/dates';
import { useAction } from '@/utils/useAction';
import { useRhythm } from './useRhythm';

export interface TaskCardProps {
  task: ScheduledTask;
  /** Пишет ли человек в этом чате. */
  canCancel: boolean;
  onOpenThread: () => void;
  onChanged: () => void;
}

const BLOCKED: Record<TaskBlocked, string> = {
  archived: 'schedule.blockedArchived',
  project_frozen: 'schedule.blockedProject',
  chat_frozen: 'schedule.blockedChat',
  asker_gone: 'schedule.blockedAsker',
  agent_silent: 'schedule.blockedAgent',
};

/** Задача по расписанию: что, как часто и когда в следующий раз, кто попросил.
 *  Ставит и меняет её бот, человек может только отменить. */
export const TaskCard = ({ task, canCancel, onOpenThread, onChanged }: TaskCardProps) => {
  const { t } = useTranslation();
  const { act, busy } = useAction(onChanged);
  const rhythm = useRhythm(task);
  const names = { name: task.asked_by_name, agent: task.agent_name };
  // Идущий прогон показываем и у той, что больше не запустится.
  const state = task.running
    ? ({ label: 'schedule.running', variant: 'info' } as const)
    : task.missed
      ? ({ label: 'schedule.missed', variant: 'warn' } as const)
      : task.blocked && ({ label: 'schedule.stopped', variant: 'warn' } as const);

  return (
    <Card data-testid="scheduled-task">
      <div className="flex items-start gap-2">
        <h3 className="min-w-0 flex-1 break-words text-sm font-semibold">{task.title}</h3>
        {state && (
          <Badge variant={state.variant} className="mr-0 shrink-0">
            {t(state.label)}
          </Badge>
        )}
      </div>
      <p className="mt-1 text-sm">{rhythm}</p>
      <CardMeta className="mt-1 space-y-0.5">
        {task.next_at && (
          <p>
            {t('schedule.next')}{' '}
            <time dateTime={task.next_at} title={formatDateTime(task.next_at)}>
              {formatMoment(task.next_at)}
            </time>
          </p>
        )}
        <p>{t('schedule.people', names)}</p>
      </CardMeta>
      {(task.blocked || task.missed) && (
        <p data-testid="task-blocked" className="mt-2 text-xs text-warning">
          {t(task.blocked ? BLOCKED[task.blocked] : 'schedule.missedReason', names)}
        </p>
      )}
      <p className="mt-2 line-clamp-3 whitespace-pre-wrap break-words text-xs text-muted-foreground" title={task.text}>
        {task.text}
      </p>
      <div className="mt-3 flex items-center justify-between gap-2">
        <Button variant="ghost" size="sm" className="-ml-2 px-2" onClick={onOpenThread}>
          {t('schedule.thread')}
        </Button>
        {canCancel && (
          <ConfirmButton
            variant="outline"
            size="sm"
            disabled={busy}
            dialogTitle={t('schedule.cancelConfirmTitle')}
            dialogMessage={t('schedule.cancelConfirmMessage', { title: task.title })}
            confirmLabel={t('schedule.cancel')}
            dismissLabel={t('schedule.keep')}
            onConfirm={() => act(() => scheduleApi.cancel(task.id), null, 'schedule.cancelFailed')}
          >
            {t('schedule.cancel')}
          </ConfirmButton>
        )}
      </div>
    </Card>
  );
};
