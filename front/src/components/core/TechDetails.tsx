import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

/** Свёрнутый блок с ветками и станциями. Участнику нужен результат, а не они:
 *  сразу их не видно, но и доступ не отнят. Админу то же показывают без блока. */
export const TechDetails = ({ children }: { children: ReactNode }) => {
  const { t } = useTranslation();
  return (
    <details data-testid="tech-details" className="group/tech mt-2 text-sm">
      <summary className="flex w-fit cursor-pointer items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
        <ChevronRight className="h-3.5 w-3.5 shrink-0 transition-transform group-open/tech:rotate-90" />
        {t('common.techDetails')}
      </summary>
      <div className="mt-2 space-y-2">{children}</div>
    </details>
  );
};
