import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { cn } from '@/lib/utils';
import type { Loaded } from '@/utils/useLoad';

interface LoadedListProps<T> {
  list: Loaded<T[]>;
  /** Что сказать, если список не загрузился и если он пуст. */
  error: string;
  empty: string;
  children: (items: T[]) => ReactNode;
}

/** Список из `useLoad`: пока его нет или он пуст — строка об этом. */
export function LoadedList<T>({ list: { data, failed }, error, empty, children }: LoadedListProps<T>) {
  const { t } = useTranslation();
  if (!failed && data?.length) return children(data);
  return (
    <div className={cn('mt-1 text-sm', failed ? 'text-destructive' : 'text-muted-foreground')}>
      {failed ? error : data ? empty : t('common.loading')}
    </div>
  );
}
