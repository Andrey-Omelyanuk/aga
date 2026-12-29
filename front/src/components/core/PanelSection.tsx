import type { ReactNode } from 'react';

interface PanelSectionProps {
  title: string;
  /** Справа от заголовка. */
  action?: ReactNode;
  children: ReactNode;
}

/** Раздел боковой панели чата: заголовок остаётся виден, пока раздел листают.
 *  Место справа в нём — под крестик панели на узком экране. */
export const PanelSection = ({ title, action, children }: PanelSectionProps) => (
  <section>
    <header className="sticky top-0 z-10 flex min-h-14 items-center gap-2 border-b border-border bg-background py-2 pl-4 pr-14 lg:pr-4">
      <h2 className="min-w-0 flex-1 truncate text-sm font-semibold">{title}</h2>
      {action}
    </header>
    <div className="p-3">{children}</div>
  </section>
);
