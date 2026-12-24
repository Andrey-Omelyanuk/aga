import { useEffect, useMemo } from 'react';
import { Model, ObjectInput, Query, QueryProps } from 'mobx-model-ui';

/** Хуки mobx-model-ui: запросы и поля выбора объекта. */

// Query создаётся один раз на жизнь компонента (как useRef): смена аргументов
// между рендерами намеренно не пересоздаёт его — отсюда пустые зависимости.
const useModelQuery = <M extends typeof Model>(
  model: M,
  factory: 'getQuery' | 'getQueryCacheSync',
  options?: QueryProps<InstanceType<M>>,
): [Query<InstanceType<M>>, Promise<boolean>] => {
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const query = useMemo(() => (model as any)[factory](options) as Query<InstanceType<M>>, []);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const ready = useMemo<Promise<boolean>>(() => query.ready() as Promise<boolean>, []);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => () => query.destroy(), []);
  return [query, ready];
};

export const useQuery = <M extends typeof Model>(model: M, options?: QueryProps<InstanceType<M>>) =>
  useModelQuery(model, 'getQuery', options);

export const useQueryCacheSync = <M extends typeof Model>(model: M, options?: QueryProps<InstanceType<M>>) =>
  useModelQuery(model, 'getQueryCacheSync', options);

export const useObjectInput = <M extends Model>(
  createObjectInput: () => ObjectInput<M>,
  reset?: boolean,
) => {
  const input = useMemo(() => createObjectInput(), []);
  useEffect(
    () => () => {
      if (reset) input.set(undefined);
      input.destroy();
    },
    [],
  );
  return input;
};
