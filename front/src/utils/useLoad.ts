import { useCallback, useEffect, useState } from 'react';

export interface Loaded<T> {
  /** Последний удачный ответ; ещё не было — null. */
  data: T | null;
  /** Последний запрос не удался. */
  failed: boolean;
}

const EMPTY = { data: null, failed: false };

/** Данные, которые компонент загружает сам: при появлении, при смене `deps` и
 *  по `reload`. Ответ старше уже показанного отбрасывается. Со сменой `deps`
 *  прежние данные убираются сразу, с `keep` — остаются до нового ответа. */
export function useLoad<T>(
  load: () => Promise<T>,
  deps: unknown[],
  { keep = false } = {},
): Loaded<T> & { reload: () => Promise<void> } {
  const [state, setState] = useState<Loaded<T>>(EMPTY);
  // Номера последнего запроса и того, чей ответ показан: при частых `reload`
  // показывается каждый свежий ответ, а не только последнего запроса.
  const [seq] = useState({ latest: 0, shown: 0 });

  const reload = useCallback(async () => {
    const request = ++seq.latest;
    const show = (next: (s: Loaded<T>) => Loaded<T>) => {
      if (request <= seq.shown) return;
      seq.shown = request;
      setState(next);
    };
    try {
      const data = await load();
      show(() => ({ data, failed: false }));
    } catch {
      show((s) => ({ ...s, failed: true }));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);

  useEffect(() => {
    if (!keep) setState(EMPTY);
    void reload();
    return () => {
      seq.shown = seq.latest;
    };
  }, [reload, keep, seq]);

  return { ...state, reload };
}
