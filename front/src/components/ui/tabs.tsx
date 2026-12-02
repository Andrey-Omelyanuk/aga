import { cn } from '@/lib/utils';

export interface Tab<T extends string> {
  value: T;
  label: string;
}

// Вид shadcn/ui Tabs (TabsList/TabsTrigger). Это навигация кнопками, а не
// Radix Tabs: вкладки переключают страницы, панелей у них нет.
export function Tabs<T extends string>({
  tabs,
  value,
  onChange,
}: {
  tabs: Array<Tab<T>>;
  value: T;
  onChange: (value: T) => void;
}) {
  return (
    <nav className="inline-flex h-9 items-center gap-0.5 rounded-lg bg-muted p-1 text-muted-foreground">
      {tabs.map((tab) => (
        <button
          key={tab.value}
          onClick={() => onChange(tab.value)}
          aria-current={value === tab.value ? 'page' : undefined}
          className={cn(
            'inline-flex h-7 cursor-pointer items-center justify-center whitespace-nowrap rounded-md px-3 text-sm font-medium transition-all focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring',
            value === tab.value
              ? 'bg-background text-foreground shadow'
              : 'hover:text-foreground',
          )}
        >
          {tab.label}
        </button>
      ))}
    </nav>
  );
}

export function EmptyState({ children }: { children: React.ReactNode }) {
  return <div className="py-16 text-center text-muted-foreground">{children}</div>;
}
