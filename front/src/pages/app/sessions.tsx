import { observer } from 'mobx-react-lite';
import { useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { STRING, Variable } from 'mobx-model-ui';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/tabs';
import { StringInput } from '@/components/core/inputs';
import { Page } from '@/components/core/Page';
import { Chat, openSession } from '@/models/chat';
import { useApp } from '@/store-hooks';
import { useInput, useQuery } from '@/utils/mobx';
import { toaster } from '@/utils/toaster';

// Сессия — чат проекта: открывается по активному проекту, станцию не
// выбирает и не занимает. Станцию под работу займёт агент.
const SessionsPage = observer(() => {
  const { t } = useTranslation();
  const { activeProject } = useApp();
  const navigate = useNavigate();

  const [chats] = useQuery(Chat, { autoupdate: true });
  const titleInput = useInput(() => new Variable(STRING(), { value: '' }));

  const projectName = (id: number): string => {
    const p = activeProject.options.items.find((x) => x.id === id);
    return p ? p.name : `${t('sessions.projectNumber')}${id}`;
  };

  // В замороженном проекте сессий не открывают.
  const frozen = !!activeProject.options.items.find((x) => x.id === activeProject.value)?.frozen;

  const open = async () => {
    const projectId = activeProject.value;
    if (projectId === undefined || projectId === null) {
      toaster.show({ message: t('sessions.selectProject'), intent: 'danger' });
      return;
    }
    try {
      const chat = await openSession(Number(projectId), titleInput.value || undefined);
      titleInput.set('');
      navigate(`/chat/${chat.id}`);
    } catch {
      toaster.show({ message: t('sessions.failedToOpen'), intent: 'danger' });
    }
  };

  return (
    <Page queries={[chats]}>
      <div className="mb-4 flex items-center gap-2">
        <StringInput input={titleInput} placeholder={t('sessions.sessionName')} />
        <Button onClick={open} disabled={frozen}>
          {t('sessions.openSession')}
        </Button>
        {frozen && <span className="text-sm text-muted-foreground">{t('sessions.projectFrozen')}</span>}
      </div>
      {chats.items.length === 0 && <EmptyState>{t('sessions.noSessions')}</EmptyState>}
      {chats.items.map((chat) => (
        <Card key={chat.id}>
          <CardTitle>
            {chat.title || `${t('chat.sessionNumber')}${chat.id}`}{' '}
            <Badge variant={chat.isOpen ? 'ok' : 'warn'}>{chat.state}</Badge>
          </CardTitle>
          <CardMeta>
            {chat.project_id ? projectName(chat.project_id) : t('sessions.noProject')}
            {t('sessions.createdBy')}
            {chat.created_by_id}
          </CardMeta>
          <div className="mt-1.5 flex gap-2">
            <Button variant="outline" size="sm" onClick={() => navigate(`/chat/${chat.id}`)}>
              {t('sessions.openInChat')}
            </Button>
            {chat.isOpen && (
              <Button
                variant="outline"
                size="sm"
                onClick={async () => {
                  await chat.action('close', {});
                  chats.shadowLoad();
                }}
              >
                {t('sessions.close')}
              </Button>
            )}
          </div>
        </Card>
      ))}
    </Page>
  );
});

export default SessionsPage;
