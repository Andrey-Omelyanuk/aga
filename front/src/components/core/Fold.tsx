import { observer } from 'mobx-react-lite';
import type { ComponentPropsWithoutRef } from 'react';
import preferences from '@/services/preferences';

export interface FoldProps extends Omit<ComponentPropsWithoutRef<'details'>, 'name' | 'open' | 'onToggle'> {
  /** Имя блока: под ним ядро хранит выбор человека. */
  name: string;
  /** Как блок выглядит, пока человек его не трогал. */
  openByDefault?: boolean;
}

/** `<details>`, который помнит, свернул его человек или развернул, — и после
 *  перезагрузки, и на другом устройстве. Для блоков самого интерфейса; у записей
 *  (шаги агента, история плана) — обычный `<details>`. */
export const Fold = observer(({ name, openByDefault = false, ...rest }: FoldProps) => {
  const key = `fold-${name}`;
  const open = preferences.get<boolean>(key) ?? openByDefault;
  return (
    <details
      {...rest}
      open={open}
      // Событие приходит и тогда, когда блок открыли мы сами, — это не выбор человека.
      onToggle={(e) => {
        if (e.currentTarget.open !== open) preferences.set(key, e.currentTarget.open);
      }}
    />
  );
});
