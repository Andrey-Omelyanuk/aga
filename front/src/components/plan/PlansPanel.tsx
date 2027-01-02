import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Link } from 'react-router-dom';
import { Fold } from '@/components/core/Fold';
import { LoadedList } from '@/components/core/LoadedList';
import { PanelSection } from '@/components/core/PanelSection';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import type { Plan } from '@/models/plan';
import type { Loaded } from '@/utils/useLoad';
import { PlanCard } from './PlanCard';

export interface PlansPanelProps {
  plans: Loaded<Plan[]>;
  /** Узкий экран: панель открыта поверх чата. На широком она видна всегда. */
  open: boolean;
  onClose: () => void;
  onChanged: () => void;
  /** Разделы над планами. */
  children?: ReactNode;
}

/** Панель справа от чата. Планы: открытые целиком, закрытые свёрнуты. */
export const PlansPanel = ({ plans, open, onClose, onChanged, children }: PlansPanelProps) => {
  const { t } = useTranslation();
  const cards = (items: Plan[]) =>
    items.map((plan) => <PlanCard key={plan.id} plan={plan} onChanged={onChanged} />);

  return (
    <aside
      data-testid="plans-panel"
      aria-label={t('plans.title')}
      className={cn(
        'min-w-0 flex-col bg-background lg:static lg:z-auto lg:flex lg:w-[320px] lg:shrink-0 lg:border-l lg:border-border',
        open ? 'absolute inset-0 z-30 flex' : 'hidden',
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto">
        {children}
        <PanelSection
          title={t('plans.title')}
          action={
            <Link className="link text-xs" to="/plans">
              {t('plans.all')}
            </Link>
          }
        >
          <LoadedList list={plans} error={t('plans.loadError')} empty={t('plans.emptyChat')}>
            {(items) => {
              const closed = items.filter((plan) => plan.state !== 'open');
              return (
                <>
                  {cards(items.filter((plan) => plan.state === 'open'))}
                  {closed.length > 0 && (
                    <Fold name="closed-plans" data-testid="closed-plans" className="group/closed">
                      <summary className="flex cursor-pointer items-center gap-1.5 py-2 text-sm text-muted-foreground hover:text-foreground">
                        <ChevronRight className="h-4 w-4 shrink-0 transition-transform group-open/closed:rotate-90" />
                        {t('plans.closedCount', { count: closed.length })}
                      </summary>
                      {cards(closed)}
                    </Fold>
                  )}
                </>
              );
            }}
          </LoadedList>
        </PanelSection>
      </div>
      <Button
        variant="ghost"
        size="sm"
        className="absolute right-2 top-3 z-20 px-2 lg:hidden"
        aria-label={t('plans.close')}
        onClick={onClose}
      >
        ✕
      </Button>
    </aside>
  );
};
