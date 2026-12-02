import { forwardRef, type SelectHTMLAttributes } from 'react';
import { cn } from '@/lib/utils';

// Нативный <select> в стиле shadcn/ui Input: формы и тесты работают с
// обычным select (Radix Select здесь не нужен).
export const Select = forwardRef<
  HTMLSelectElement,
  SelectHTMLAttributes<HTMLSelectElement>
>(function Select({ className, children, ...props }, ref) {
  return (
    <select
      ref={ref}
      className={cn(
        'h-9 rounded-md border border-input bg-background px-3 text-base shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 md:text-sm',
        className,
      )}
      {...props}
    >
      {children}
    </select>
  );
});
