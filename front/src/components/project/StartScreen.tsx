import { useTranslation } from 'react-i18next';
import { Link } from 'react-router-dom';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import type { Team } from '@/models/project';
import { ProjectCreate } from './ProjectList';

export interface StartScreenProps {
  isAdmin: boolean;
  /** Команды, которым можно дать проект: свои, админу — все. */
  createTeams: Team[];
  /** Что админ уже сделал. */
  done?: { llm: boolean; bot: boolean; team: boolean };
  /** Имя проекта настроек: он есть у админа с самого начала. */
  settings?: string;
  onOpenSettings?: () => void;
  onCreated: (projectId: number) => void;
}

/** Стартовый экран на месте чатов, пока нет ни одного проекта (чат бывает
 *  только в проекте). Админу — шаги до первого чата; члену команды — форма
 *  проекта; человеку без команды — кто его добавит. Внизу у админа — вход в
 *  проект настроек: остальные шаги можно попросить у бота-админа. */
export const StartScreen = (props: StartScreenProps) => {
  const { isAdmin, createTeams, done, settings, onOpenSettings, onCreated } = props;
  const { t } = useTranslation();
  const canCreate = createTeams.length > 0;

  const steps = [
    { key: 'llm', to: '/config/llms', title: t('start.llm'), hint: t('start.llmHint'), done: done?.llm, optional: true },
    { key: 'bot', to: '/config/users', title: t('start.bot'), hint: t('start.botHint'), done: done?.bot, optional: true },
    { key: 'team', to: '/config/teams', title: t('start.team'), hint: t('start.teamHint'), done: done?.team },
    { key: 'project', to: '/config/projects', title: t('start.project'), hint: t('start.projectHint') },
  ];

  return (
    <section
      data-testid="start-screen"
      className="mx-auto flex w-full max-w-xl flex-col gap-4 p-4 sm:p-8"
    >
      <h1 className="text-xl font-semibold">{t('start.title')}</h1>
      <p className="text-sm text-muted-foreground">
        {isAdmin ? t('start.adminIntro') : canCreate ? t('start.memberIntro') : t('start.noTeam')}
      </p>
      {isAdmin && (
        <ol className="flex flex-col gap-2">
          {steps.map((step, i) => (
            <li
              key={step.key}
              data-testid={`start-step-${step.key}`}
              className="flex gap-3 rounded-lg border border-border bg-card p-3.5"
            >
              <span className="w-4 shrink-0 text-sm text-muted-foreground">{i + 1}</span>
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <Link to={step.to} className="link text-sm font-medium">
                    {step.title}
                  </Link>
                  {step.optional && <Badge variant="outline">{t('start.optional')}</Badge>}
                  {step.done && <Badge variant="ok">{t('start.done')}</Badge>}
                </div>
                <p className="mt-1 text-xs text-muted-foreground">{step.hint}</p>
              </div>
            </li>
          ))}
        </ol>
      )}
      {canCreate && (
        <div className="max-w-xs">
          <ProjectCreate teams={createTeams} onCreated={onCreated} />
        </div>
      )}
      {settings && (
        <div className="flex flex-wrap items-center gap-3 border-t border-border pt-4">
          <p className="min-w-0 flex-1 text-xs text-muted-foreground">
            {t('start.settingsHint', { name: settings })}
          </p>
          <Button variant="outline" size="sm" onClick={onOpenSettings}>
            {t('start.openSettings')}
          </Button>
        </div>
      )}
    </section>
  );
};
