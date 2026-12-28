import { useEffect } from 'react';
import { planApi, type Plan, type PlanFilter } from '@/models/plan';
import pub_sub from '@/services/pub-sub';
import { throttle } from '@/utils/throttle';
import { useLoad } from '@/utils/useLoad';

/** Планы по отбору (null — показывать нечего). Перечитываются, когда план
 *  изменился или связь восстановилась: события за это время могли пропасть. */
export function usePlans(filter: PlanFilter | null) {
  const { project, state, chat } = filter ?? {};
  const none = filter === null;
  const plans = useLoad<Plan[]>(
    async () => (none ? [] : planApi.list({ project, state, chat })),
    [none, project, state, chat],
  );
  const { reload } = plans;

  useEffect(() => {
    const again = throttle(() => void reload(), 500);
    const unsubscribe = pub_sub.on_event((event) => {
      const changed =
        event.type === 'chat' &&
        event.action === 'plan_changed' &&
        (chat === undefined || event.chat_id === chat);
      if (changed || event.type === 'connected') again();
    });
    return () => {
      again.cancel();
      unsubscribe();
    };
  }, [reload, chat]);

  return plans;
}
