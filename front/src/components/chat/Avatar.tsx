import { cn } from '@/lib/utils';
import { isBotKind } from '@/models/core';

const COLORS = [
  'bg-sky-700',
  'bg-amber-700',
  'bg-violet-700',
  'bg-rose-700',
  'bg-emerald-700',
  'bg-indigo-700',
  'bg-slate-600',
];

export interface AvatarProps {
  id: number;
  name: string;
  kind?: string | null;
  size?: 'sm' | 'md';
  className?: string;
}

/** Буква имени на цвете, постоянном для пользователя. Бот — скруглённый
 *  квадрат, человек — круг: агент, отвечающий за человека, не выделяется. */
export function Avatar({ id, name, kind, size = 'md', className }: AvatarProps) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        'flex shrink-0 select-none items-center justify-center font-semibold uppercase text-white',
        size === 'md' ? 'h-8 w-8 text-xs' : 'h-6 w-6 text-[10px]',
        isBotKind(kind) ? 'rounded-md' : 'rounded-full',
        COLORS[Math.abs(id) % COLORS.length],
        className,
      )}
    >
      {name.replace(/^#/, '').slice(0, 1)}
    </span>
  );
}
