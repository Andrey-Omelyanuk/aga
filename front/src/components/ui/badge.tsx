import type { ReactNode } from 'react';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from '@/lib/utils';

// shadcn/ui Badge + статусные варианты (ok/warn/info) — полупрозрачная
// заливка, читается в светлой и тёмной теме.
const badgeVariants = cva(
  'mr-1 inline-flex items-center rounded-md border px-2 py-0.5 text-xs font-medium transition-colors',
  {
    variants: {
      variant: {
        default: 'border-transparent bg-primary text-primary-foreground',
        secondary: 'border-transparent bg-secondary text-secondary-foreground',
        destructive: 'border-transparent bg-destructive/15 text-destructive',
        outline: 'text-foreground',
        ok: 'border-transparent bg-emerald-500/15 text-emerald-700 dark:text-emerald-400',
        warn: 'border-transparent bg-amber-500/15 text-amber-700 dark:text-amber-400',
        info: 'border-transparent bg-sky-500/15 text-sky-700 dark:text-sky-400',
      },
    },
    defaultVariants: {
      variant: 'ok',
    },
  },
);

export function Badge({
  variant,
  children,
  className,
}: VariantProps<typeof badgeVariants> & {
  children: ReactNode;
  className?: string;
}) {
  return <span className={cn(badgeVariants({ variant }), className)}>{children}</span>;
}
