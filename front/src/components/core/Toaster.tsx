import { observer } from 'mobx-react-lite';
import { cn } from '@/lib/utils';
import { toaster, type ToastIntent } from '@/utils/toaster';

const intentStyles: Record<ToastIntent, string> = {
  success: 'bg-emerald-600 text-white',
  danger: 'bg-destructive text-destructive-foreground',
  primary: 'bg-primary text-primary-foreground',
};

export const Toaster = observer(() => {
  if (toaster.toasts.length === 0) return null;
  return (
    <div className="fixed inset-x-3 top-3 z-50 flex flex-col gap-2 sm:inset-x-auto sm:right-4 sm:top-4 sm:max-w-sm">
      {toaster.toasts.map((toast) => (
        <div
          key={toast.id}
          className={cn('rounded-md px-4 py-2 text-sm shadow-lg', intentStyles[toast.intent])}
          onClick={() => toaster.dismiss(toast.id)}
        >
          {toast.message}
        </div>
      ))}
    </div>
  );
});