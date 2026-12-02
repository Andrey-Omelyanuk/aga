import type { HTMLAttributes, ReactNode } from 'react';
import { cn } from '@/lib/utils';

// shadcn/ui Card (компактный: отступы списков страниц сохранены).
export function Card({ className, children, ...props }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        'mb-2.5 rounded-lg border bg-card p-3.5 text-card-foreground shadow-sm',
        className,
      )}
      {...props}
    >
      {children}
    </div>
  );
}

export function CardTitle({ className, children }: { className?: string; children: ReactNode }) {
  return <h4 className={cn('mb-1 text-sm font-medium leading-none', className)}>{children}</h4>;
}

export function CardMeta({ className, children }: { className?: string; children: ReactNode }) {
  return <div className={cn('text-xs text-muted-foreground', className)}>{children}</div>;
}
