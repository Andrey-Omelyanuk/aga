import { observer } from 'mobx-react-lite';
import { Archive, ArchiveRestore, Clock, ListChecks, Trash2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { chatApi, type Chat } from '@/models/chat';
import me from '@/services/me';
import { useAction } from '@/utils/useAction';
import { Avatar } from './Avatar';
import { ShareDialog } from './ShareDialog';

const MAX_AVATARS = 5;

export interface ChatHeaderProps {
  chat: Chat;
  projectName?: string;
  /** Телефон: назад к списку чатов. */
  onBack: () => void;
  /** Сколько в чате открытых планов. */
  openPlans: number;
  /** Узкий экран: открыть планы поверх чата. */
  onPlans: () => void;
  /** Показать задачи чата по расписанию. */
  onTasks: () => void;
  onChanged: () => void;
}

/** Шапка чата: название, проект (у закрытого чата — кто его видит), участники;
 *  «Поделиться»; владельцу и админу — архив: убрать в него, вернуть, удалить. */
export const ChatHeader = observer((props: ChatHeaderProps) => {
  const { chat, projectName, onBack, openPlans, onPlans, onTasks, onChanged } = props;
  const { t } = useTranslation();
  const { act, busy } = useAction(onChanged);
  const archived = chat.state !== 'OPEN';
  // Замороженным чатом распоряжается только админ.
  const canManage =
    !!me.user && (me.user.is_super_user || (chat.created_by_id === me.user.id && !chat.frozen));
  const people = chat.participants ?? [];
  const tasks = chat.scheduled?.length ?? 0;

  return (
    <header className="flex min-h-14 items-center gap-3 border-b border-border px-4 py-2">
      <Button
        variant="ghost"
        size="sm"
        className="-ml-2 px-2 md:hidden"
        aria-label={t('common.back')}
        onClick={onBack}
      >
        ←
      </Button>
      <div className="min-w-0 flex-1">
        <h1 className="truncate text-sm font-semibold" title={chat.title || undefined}>
          {chat.title || t('chat.untitled')}
        </h1>
        <p className="truncate text-xs text-muted-foreground">
          {[chat.is_private ? t('chat.privateNote') : projectName, archived && t('chat.archived')].filter(Boolean).join(', ')}
        </p>
      </div>
      {people.length > 0 && (
        <div
          className="hidden shrink-0 items-center sm:flex"
          role="img"
          aria-label={`${t('chat.participants')}: ${people.map((p) => p.name).join(', ')}`}
          title={people.map((p) => p.name).join(', ')}
        >
          {people.slice(0, MAX_AVATARS).map((p) => (
            <Avatar key={p.id} {...p} size="sm" className="-ml-1.5 ring-2 ring-background first:ml-0" />
          ))}
          {people.length > MAX_AVATARS && (
            <span className="ml-1 text-xs text-muted-foreground">+{people.length - MAX_AVATARS}</span>
          )}
        </div>
      )}
      {tasks > 0 && (
        <Button
          data-testid="tasks-count"
          variant="ghost"
          size="sm"
          className="px-2"
          aria-label={t('schedule.count', { count: tasks })}
          title={t('schedule.count', { count: tasks })}
          onClick={onTasks}
        >
          <Clock />
          {tasks}
        </Button>
      )}
      <Button
        variant="ghost"
        size="sm"
        className="px-2 lg:hidden"
        aria-label={t('plans.title')}
        onClick={onPlans}
      >
        <ListChecks />
        {openPlans > 0 && openPlans}
      </Button>
      <ShareDialog chat={chat} onChanged={onChanged} />
      {canManage && !archived && (
        <Button
          variant="outline"
          size="sm"
          className="px-2"
          aria-label={t('chat.toArchive')}
          title={t('chat.toArchive')}
          disabled={busy}
          onClick={() => void act(() => chatApi.archive(chat.id), null, 'chat.archiveFailed')}
        >
          <Archive />
        </Button>
      )}
      {canManage && archived && (
        <>
          <Button
            variant="outline"
            size="sm"
            className="px-2"
            aria-label={t('chat.restore')}
            title={t('chat.restore')}
            disabled={busy}
            onClick={() => void act(() => chatApi.restore(chat.id), null, 'chat.restoreFailed')}
          >
            <ArchiveRestore />
          </Button>
          <ConfirmButton
            variant="outline"
            size="sm"
            className="px-2"
            aria-label={t('chat.remove')}
            title={t('chat.remove')}
            disabled={busy}
            dialogTitle={t('chat.removeConfirmTitle')}
            dialogMessage={t('chat.removeConfirmMessage')}
            confirmLabel={t('chat.remove')}
            onConfirm={() => act(() => chatApi.remove(chat.id), null, 'chat.removeFailed')}
          >
            <Trash2 />
          </ConfirmButton>
        </>
      )}
    </header>
  );
});
