import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Page } from '@/components/core/Page';
import { StartScreen } from '@/components/project/StartScreen';
import { EmptyState } from '@/components/ui/tabs';
import { User } from '@/models/core';
import { Agent, Llm, Team, type Project } from '@/models/project';
import me from '@/services/me';
import { useQuery } from '@/utils/mobx';

interface StartProps {
  /** Проект настроек — есть только у админа. */
  settings?: Project;
  onOpenSettings: () => void;
  onCreated: (projectId: number) => void;
}

/** Стартовый экран с данными: чем заполнены шаги, решает то, что уже есть. */
const StartPage = observer(({ settings, onOpenSettings, onCreated }: StartProps) => {
  const { t } = useTranslation();
  const [teams] = useQuery(Team, { autoupdate: true });
  const [llms] = useQuery(Llm, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  const [agents] = useQuery(Agent, { autoupdate: true });

  const bots = new Set(users.items.filter((u) => u.isBot).map((u) => u.id));
  return (
    <Page queries={[teams, llms, users, agents]}>
      {teams.error ? (
        // Без списка команд сказали бы «вы не в команде» тому, кто в ней.
        <EmptyState>{t('start.loadError')}</EmptyState>
      ) : (
        <StartScreen
          isAdmin={me.is_admin}
          createTeams={me.is_admin ? teams.items : teams.items.filter((tm) => tm.hasMember(me.user?.id))}
          done={{
            llm: llms.items.length > 0,
            // Бот без настроенного агента не ответит — шаг ещё не сделан.
            bot: agents.items.some((a) => bots.has(a.user_id)),
            team: teams.items.length > 0,
          }}
          settings={settings?.name}
          onOpenSettings={onOpenSettings}
          onCreated={onCreated}
        />
      )}
    </Page>
  );
});

export default StartPage;
