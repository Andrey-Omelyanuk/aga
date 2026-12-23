import { useTranslation } from 'react-i18next';
import { errorText } from '@/models/project';
import { toaster } from '@/utils/toaster';

/** Действие с уведомлением об исходе: `ok` и `fail` — ключи переводов, к
 *  отказу добавляется причина от ядра. Возвращает, удалось ли. */
export function useAction() {
  const { t } = useTranslation();
  return async (action: () => Promise<unknown>, ok: string, fail: string): Promise<boolean> => {
    try {
      await action();
      toaster.show({ message: t(ok), intent: 'success' });
      return true;
    } catch (e) {
      const reason = errorText(e);
      toaster.show({ message: reason ? `${t(fail)}: ${reason}` : t(fail), intent: 'danger' });
      return false;
    }
  };
}
