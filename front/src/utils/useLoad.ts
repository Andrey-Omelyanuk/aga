import { useCallback, useEffect, useRef, useState } from 'react';

export interface Loaded<T> {
  /** Последний удачный ответ; ещё не было — null. */
  data: T | null;
  /** Последний запрос не удался. */
  failed: boolean;
}

const EMPTY = { data: null, failed: false };

/** Данные, которые компонент загружает сам: при появлении, при смене `deps` и
 *  по `reload`. Ответ устаревшего запроса отбрасывается. Со сменой `deps`
 *  прежние данные убираются сразу, с `keep` — остаются до нового ответа. */
export function useLoad<T>(
  load: () => Promise<T>,
  deps: unknown[],
  { keep = false } = {},
): Loaded<T> & { reload: () => Promise<void> } {
  const [state, setState] = useState<Loaded<T>>(EMPTY);
  const latest = useRef(0);

  const reload = useCallback(async () => {
    const request = ++latest.current;
    try {
      const data = await load();
      if (request === latest.current) setState({ data, failed: false });
    } catch {
      if (request === latest.current) setState((s) => ({ ...s, failed: true }));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);

  useEffect(() => {
    if (!keep) setState(EMPTY);
    void reload();
    return () => {
      latest.current++;
    };
  }, [reload, keep]);

  return { ...state, reload };
}
