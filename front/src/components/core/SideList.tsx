import { observer } from 'mobx-react-lite';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { EmptyState } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';

interface SideListProps<T> {
  label: string;
  items: T[];
  selectedId: number | null;
  onSelect: (id: number) => void;
  testId: (item: T) => string;
  /** Что сказать вместо строк, если их нет. */
  empty: string;
  /** Содержимое строки. */
  children: (item: T) => ReactNode;
  /** Кнопки и ссылки строки, справа от выбора. */
  actions?: (item: T) => ReactNode;
  /** Над списком: формы создания, поиск — каждая в `SideSection`. */
  header?: ReactNode;
  footer?: ReactNode;
  className?: string;
}

/** Блок колонки, отделённый от списка чертой. */
export const SideSection = ({ children }: { children: ReactNode }) => (
  <div className="space-y-2 border-b border-border p-2">{children}</div>
);

const SideListView = <T extends { id: number }>(props: SideListProps<T>) => {
  const { label, items, selectedId, onSelect, testId, empty, children, actions, header, footer, className } = props;
  return (
    <div
      aria-label={label}
      className={cn('flex w-full shrink-0 flex-col border-r border-border bg-background md:w-64', className)}
    >
      {header}
      {items.length === 0 ? (
        <EmptyState>{empty}</EmptyState>
      ) : (
        <div className="flex-1 overflow-y-auto p-2">
          {items.map((item) => (
            <div
              key={item.id}
              className={cn(
                'mb-1 flex items-center gap-1 rounded-md transition-colors',
                selectedId === item.id ? 'bg-muted' : 'hover:bg-muted/50',
              )}
            >
              <button
                data-testid={testId(item)}
                aria-current={selectedId === item.id ? 'true' : undefined}
                onClick={() => onSelect(item.id)}
                className="min-w-0 flex-1 cursor-pointer rounded-md px-2.5 py-2 text-left"
              >
                {children(item)}
              </button>
              {actions?.(item)}
            </div>
          ))}
        </div>
      )}
      {footer}
    </div>
  );
};

/** Колонка списка слева от деталей: строка выбирает запись. */
export const SideList = observer(SideListView) as typeof SideListView;

/** Имя записи в строке списка. */
export const SideTitle = ({ children }: { children: ReactNode }) => (
  <span className="block truncate text-sm font-medium text-foreground">{children}</span>
);

interface ListWithDetailsProps {
  list: ReactNode;
  /** Запись открыта. На телефоне видно что-то одно: список либо запись. */
  open: boolean;
  /** «Назад» к списку на телефоне. */
  onBack: () => void;
  children: ReactNode;
}

/** Страница «список и детали»: слева `SideList`, справа — выбранная запись. */
export const ListWithDetails = ({ list, open, onBack, children }: ListWithDetailsProps) => {
  const { t } = useTranslation();
  return (
    <div className="flex h-full overflow-hidden">
      <div className={cn('w-full md:flex md:w-auto', open ? 'hidden' : 'flex')}>{list}</div>
      <div className={cn('min-w-0 flex-1 overflow-y-auto p-4 sm:p-6 md:block', !open && 'hidden')}>
        {open && (
          <button className="link mb-3 text-sm md:hidden" onClick={onBack}>
            ← {t('common.back')}
          </button>
        )}
        {children}
      </div>
    </div>
  );
};
