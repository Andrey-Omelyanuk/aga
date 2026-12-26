import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { cn } from '@/lib/utils';
import { isPrivate, plainPreview, type Chat } from '@/models/chat';
import { daysAgo, formatShort } from '@/utils/dates';
import { WorkingDot } from './WorkingDot';

export interface ChatListProps {
  chats: Chat[];
  currentId: number | null;
  onSelect: (id: number) => void;
  /** Свёрнутый сайдбар: только первые буквы чатов с подсказкой-заголовком. */
  compact?: boolean;
}

type GroupKey = 'waiting' | 'private' | 'today' | 'earlier' | 'closed';

/** Куда попадает чат: сперва то, что ждёт человека. */
function groupOf(chat: Chat): GroupKey {
  if (chat.state !== 'OPEN') return 'closed';
  if (chat.pending_question) return 'waiting';
  if (isPrivate(chat)) return 'private';
  // Новый чат без сообщений — среди сегодняшних.
  return chat.last_message && daysAgo(chat.last_message.created_at) > 0 ? 'earlier' : 'today';
}

/** Список чатов: ждущие ответа, чаты с суперадмином, сегодняшние, ранние и
 *  закрытые (свёрнуты). У строки — время и последняя реплика либо статус. */
export const ChatList = observer((props: ChatListProps) => {
  const { t } = useTranslation();
  const { chats, currentId, compact = false } = props;
  const groups: Record<GroupKey, Chat[]> = {
    waiting: [],
    private: [],
    today: [],
    earlier: [],
    closed: [],
  };
  for (const chat of chats) groups[groupOf(chat)].push(chat);

  const labels: Record<GroupKey, string> = {
    waiting: t('chat.groupWaiting'),
    private: t('chat.groupPrivate'),
    today: t('chat.today'),
    earlier: t('chat.groupEarlier'),
    closed: t('chat.groupClosed'),
  };

  const rows = (items: Chat[]) =>
    items.map((chat) => (
      <ChatRow
        key={chat.id}
        chat={chat}
        current={chat.id === currentId}
        compact={compact}
        onSelect={props.onSelect}
      />
    ));

  if (compact) {
    return (
      <div className="flex-1 overflow-y-auto p-1.5">
        {rows([...groups.waiting, ...groups.private, ...groups.today, ...groups.earlier])}
      </div>
    );
  }

  return (
    <div className="flex-1 overflow-y-auto p-2">
      {(['waiting', 'private', 'today', 'earlier'] as const).map(
        (key) =>
          groups[key].length > 0 && (
            <section key={key} className="mb-2">
              <h2 className="px-2.5 pb-1 pt-2 text-xs text-muted-foreground">{labels[key]}</h2>
              {rows(groups[key])}
            </section>
          ),
      )}
      {groups.closed.length > 0 && (
        <details open={groups.closed.some((c) => c.id === currentId) || undefined}>
          <summary className="cursor-pointer px-2.5 pb-1 pt-2 text-xs text-muted-foreground hover:text-foreground">
            {labels.closed}: {groups.closed.length}
          </summary>
          {rows(groups.closed)}
        </details>
      )}
    </div>
  );
});

interface ChatRowProps {
  chat: Chat;
  current: boolean;
  compact: boolean;
  onSelect: (id: number) => void;
}

const ChatRow = observer(({ chat, current, compact, onSelect }: ChatRowProps) => {
  const { t } = useTranslation();
  const label = chat.title || t('chat.untitled');
  // Открытый чат читают прямо сейчас.
  const unread = current ? 0 : (chat.unread ?? 0);
  const working = chat.working ?? [];
  const last = chat.last_message;
  const rowClass = cn(
    'relative mb-0.5 w-full cursor-pointer rounded-md text-left transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring',
    current ? 'bg-primary-soft' : 'hover:bg-muted',
  );

  if (compact) {
    return (
      <button
        title={label}
        aria-label={label}
        aria-current={current ? 'page' : undefined}
        className={cn(rowClass, 'flex h-9 items-center justify-center text-xs font-semibold uppercase')}
        onClick={() => onSelect(chat.id)}
      >
        {label.slice(0, 2)}
        {(chat.pending_question || unread > 0) && (
          <span
            className={cn(
              'absolute right-1 top-1 h-2 w-2 rounded-full',
              chat.pending_question ? 'bg-warning' : 'bg-primary',
            )}
          />
        )}
      </button>
    );
  }

  return (
    <button
      data-testid="chat-row"
      aria-current={current ? 'page' : undefined}
      className={cn(rowClass, 'block px-2.5 py-2')}
      onClick={() => onSelect(chat.id)}
    >
      <span className="flex items-baseline gap-2">
        <span
          className={cn('min-w-0 flex-1 truncate text-[13px]', unread > 0 ? 'font-semibold' : 'font-medium')}
        >
          {label}
        </span>
        {last && (
          <time className="shrink-0 text-xs text-muted-foreground" dateTime={last.created_at}>
            {formatShort(last.created_at)}
          </time>
        )}
      </span>
      <span className="mt-0.5 flex items-center gap-2 text-xs text-muted-foreground">
        {chat.pending_question && chat.state === 'OPEN' ? (
          <span className="min-w-0 flex-1 truncate text-warning">{t('chat.waitsForAnswer')}</span>
        ) : working.length > 0 ? (
          <span className="flex min-w-0 flex-1 items-center gap-1.5">
            <WorkingDot />
            <span className="truncate">
              {t('chat.working', { names: working.join(', '), count: working.length })}
            </span>
          </span>
        ) : (
          <span className="min-w-0 flex-1 truncate">
            {last ? `${last.author}: ${plainPreview(last.body)}` : t('chat.noMessages')}
          </span>
        )}
        {unread > 0 && (
          <span
            data-testid="unread"
            aria-label={t('chat.unreadCount', { count: unread })}
            className="min-w-5 shrink-0 rounded-full bg-primary px-1.5 text-center text-[11px] font-semibold leading-5 text-primary-foreground"
          >
            {unread > 99 ? '99+' : unread}
          </span>
        )}
      </span>
    </button>
  );
});
