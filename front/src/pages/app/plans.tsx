import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { LoadedList } from '@/components/core/LoadedList';
import { PlanCard } from '@/components/plan/PlanCard';
import { usePlans } from '@/components/plan/usePlans';
import { Select } from '@/components/ui/select';
import type { PlanState } from '@/models/plan';
import { useApp } from '@/store-hooks';

/** Планы всех проектов, открытые первыми. Отбор — свой, а не активный проект
 *  сайдбара: тот выбран всегда, и страница показывала бы планы одного проекта. */
const PlansPage = observer(() => {
  const { t } = useTranslation();
  const projects = useApp().activeProject.options.items;
  const [project, setProject] = useState('');
  const [state, setState] = useState<PlanState | ''>('');
  const plans = usePlans({ project: project ? Number(project) : undefined, state: state || undefined });

  return (
    <div className="max-w-3xl">
      <h1 className="mb-4 text-lg font-semibold text-foreground">{t('plans.title')}</h1>
      <div className="mb-4 flex flex-wrap gap-2">
        <Select aria-label={t('plans.project')} value={project} onChange={(e) => setProject(e.target.value)}>
          <option value="">{t('plans.anyProject')}</option>
          {projects.map((p) => (
            <option key={p.id} value={String(p.id)}>
              {p.name}
            </option>
          ))}
        </Select>
        <Select
          aria-label={t('plans.state')}
          value={state}
          onChange={(e) => setState(e.target.value as PlanState | '')}
        >
          <option value="">{t('plans.anyState')}</option>
          <option value="open">{t('plans.stateOpen')}</option>
          <option value="done">{t('plans.stateDone')}</option>
          <option value="cancelled">{t('plans.stateCancelled')}</option>
        </Select>
      </div>
      <LoadedList list={plans} error={t('plans.loadError')} empty={t('plans.empty')}>
        {(items) =>
          items.map((plan) => (
            <PlanCard
              key={plan.id}
              plan={plan}
              projectName={projects.find((p) => p.id === plan.project_id)?.name}
              onChanged={() => void plans.reload()}
            />
          ))
        }
      </LoadedList>
    </div>
  );
});

export default PlansPage;
