import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toaster } from '@/utils/toaster';

/** Причина отказа ядра текстом; нет её — пусто. */
export function errorText(e: unknown): string {
  const data = (e as { response?: { data?: unknown } })?.response?.data;
  return typeof data === 'string' ? data.trim() : '';
}

/** Действие с уведомлением об исходе. `ok` и `fail` — ключи переводов (`null` —
 *  об успехе молчим), к отказу добавляется причина от ядра. После удачного
 *  действия зовётся `onDone` (перечитать данные, очистить форму). `act`
 *  возвращает, удалось ли; `busy` — действие ещё идёт. */
export function useAction(onDone?: () => void) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const act = async (action: () => Promise<unknown>, ok: string | null, fail: string): Promise<boolean> => {
    setBusy(true);
    try {
      await action();
      if (ok) toaster.show({ message: t(ok), intent: 'success' });
    } catch (e) {
      const reason = errorText(e);
      toaster.show({ message: reason ? `${t(fail)}: ${reason}` : t(fail), intent: 'danger' });
      return false;
    } finally {
      setBusy(false);
    }
    onDone?.();
    return true;
  };
  return { act, busy };
}
