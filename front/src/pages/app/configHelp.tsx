import { useTranslation } from 'react-i18next';
import { Markdown } from '@/components/core/Markdown';
import { Card, CardTitle } from '@/components/ui/card';

/** Темы справки. Тексты — в переводах (`help`), к данным справка не ходит:
 *  меняется поведение aga — правим их вручную. */
const TOPICS = [
  { title: 'help.startTitle', text: 'help.start' },
  { title: 'help.chatTitle', text: 'help.chat' },
  { title: 'help.plansTitle', text: 'help.plans' },
  { title: 'help.scheduleTitle', text: 'help.schedule' },
  { title: 'help.resultTitle', text: 'help.result' },
  { title: 'help.agentsTitle', text: 'help.agents' },
  { title: 'help.projectsTitle', text: 'help.projects' },
  { title: 'help.spacesTitle', text: 'help.spaces' },
  { title: 'help.publishTitle', text: 'help.publish' },
  { title: 'help.catalogsTitle', text: 'help.catalogs' },
  { title: 'help.usersTitle', text: 'help.users' },
];

const ConfigHelpPage = () => {
  const { t } = useTranslation();
  return (
    <div className="max-w-3xl">
      <h1 className="mb-4 text-lg font-semibold text-foreground">{t('navigation.help')}</h1>
      {TOPICS.map(({ title, text }) => (
        <Card key={title}>
          <CardTitle>{t(title)}</CardTitle>
          <Markdown content={t(text)} />
        </Card>
      ))}
    </div>
  );
};

export default ConfigHelpPage;
