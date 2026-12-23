import { cn } from '@/lib/utils';

/** Пульсирующая точка — «сейчас работает». */
export function WorkingDot({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        'inline-block h-2 w-2 shrink-0 rounded-full bg-primary motion-safe:animate-pulse',
        className,
      )}
    />
  );
}
