import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Fold } from './Fold';

export interface TechDetailsProps {
  /** Раздел, чьи это детали: каждый сворачивается сам по себе. */
  of: string;
  children: ReactNode;
}

/** Свёрнутый блок с ветками и станциями. Участнику нужен результат, а не они:
 *  сразу их не видно, но и доступ не отнят. Админу то же показывают без блока. */
export const TechDetails = ({ of, children }: TechDetailsProps) => {
  const { t } = useTranslation();
  return (
    <Fold name={`tech-${of}`} data-testid="tech-details" className="group/tech mt-2 text-sm">
      <summary className="flex w-fit cursor-pointer items-center gap-1 text-xs text-muted-foreground hover:text-foreground">
        <ChevronRight className="h-3.5 w-3.5 shrink-0 transition-transform group-open/tech:rotate-90" />
        {t('common.techDetails')}
      </summary>
      <div className="mt-2 space-y-2">{children}</div>
    </Fold>
  );
};
