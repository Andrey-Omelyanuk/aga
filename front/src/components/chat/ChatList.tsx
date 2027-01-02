import { observer } from 'mobx-react-lite';
import { Pin, PinOff } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Fold } from '@/components/core/Fold';
import { cn } from '@/lib/utils';
import { plainPreview, type Chat } from '@/models/chat';
import { formatShort } from '@/utils/dates';
import { WorkingDot } from './WorkingDot';

export interface ChatListProps {
  chats: Chat[];
  currentId: number | null;
  /** Кто смотрит: его чаты — «Мои», остальные — куда его позвали. */
  userId: number | null;
  onSelect: (id: number) => void;
  /** Закрепить чат или открепить. */
  onPin: (chat: Chat) => void;
  /** Свёрнутый сайдбар: только первые буквы чатов с подсказкой-заголовком. */
  compact?: boolean;
}

const GROUPS = ['pinned', 'mine', 'shared'] as const;
type GroupKey = (typeof GROUPS)[number] | 'archive';

function groupOf(chat: Chat, userId: number | null): GroupKey {
  if (chat.state !== 'OPEN') return 'archive';
  if (chat.pinned) return 'pinned';
  return chat.created_by_id === userId ? 'mine' : 'shared';
}

/** Список чатов: закреплённые, свои, те, куда позвали, и архив (свёрнут,
 *  пока человек не развернёт или не откроет чат из него).
 *  Первым в группе — чат, который ждёт ответа. У строки — время и последняя
 *  реплика либо статус. */
export const ChatList = observer((props: ChatListProps) => {
  const { t } = useTranslation();
  const { chats, currentId, userId, compact = false } = props;
  const groups: Record<GroupKey, Chat[]> = { pinned: [], mine: [], shared: [], archive: [] };
  const waiting = chats.filter((c) => c.pending_question);
  const others = chats.filter((c) => !c.pending_question);
  for (const chat of [...waiting, ...others]) groups[groupOf(chat, userId)].push(chat);

  const labels: Record<GroupKey, string> = {
    pinned: t('chat.groupPinned'),
    mine: t('chat.groupMine'),
    shared: t('chat.groupShared'),
    archive: t('chat.groupArchive'),
  };

  const rows = (items: Chat[]) =>
    items.map((chat) => (
      <ChatRow
        key={chat.id}
        chat={chat}
        current={chat.id === currentId}
        compact={compact}
        onSelect={props.onSelect}
        onPin={props.onPin}
      />
    ));

  if (compact) {
    return (
      <div className="flex-1 overflow-y-auto p-1.5">{rows(GROUPS.flatMap((key) => groups[key]))}</div>
    );
  }

  return (
    <div className="flex-1 overflow-y-auto p-2">
      {GROUPS.map(
        (key) =>
          groups[key].length > 0 && (
            <section key={key} className="mb-2">
              <h2 className="px-2.5 pb-1 pt-2 text-xs text-muted-foreground">{labels[key]}</h2>
              {rows(groups[key])}
            </section>
          ),
      )}
      {groups.archive.length > 0 && (
        <Fold name="archive" openByDefault={groups.archive.some((c) => c.id === currentId)}>
          <summary className="cursor-pointer px-2.5 pb-1 pt-2 text-xs text-muted-foreground hover:text-foreground">
            {labels.archive}: {groups.archive.length}
          </summary>
          {rows(groups.archive)}
        </Fold>
      )}
    </div>
  );
});

interface ChatRowProps {
  chat: Chat;
  current: boolean;
  compact: boolean;
  onSelect: (id: number) => void;
  onPin: (chat: Chat) => void;
}

const ChatRow = observer(({ chat, current, compact, onSelect, onPin }: ChatRowProps) => {
  const { t } = useTranslation();
  const label = chat.title || t('chat.untitled');
  // Открытый чат читают прямо сейчас.
  const unread = current ? 0 : (chat.unread ?? 0);
  const working = chat.working ?? [];
  const last = chat.last_message;
  // Архивный чат лежит в архиве, даже закреплённый.
  const canPin = chat.state === 'OPEN';
  const rowClass = cn(
    'relative mb-0.5 w-full rounded-md transition-colors',
    current ? 'bg-primary-soft' : 'hover:bg-muted',
  );
  const buttonClass =
    'cursor-pointer rounded-md text-left focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring';

  if (compact) {
    return (
      <button
        title={label}
        aria-label={label}
        aria-current={current ? 'page' : undefined}
        className={cn(rowClass, buttonClass, 'flex h-9 items-center justify-center text-xs font-semibold uppercase')}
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
    <div className={cn(rowClass, 'group')}>
      <button
        data-testid="chat-row"
        aria-current={current ? 'page' : undefined}
        className={cn(buttonClass, 'block w-full px-2.5 py-2')}
        onClick={() => onSelect(chat.id)}
      >
        <span className={cn('flex items-baseline gap-2', canPin && 'max-md:pr-7')}>
          <span
            className={cn('min-w-0 flex-1 truncate text-[13px]', unread > 0 ? 'font-semibold' : 'font-medium')}
          >
            {label}
          </span>
          {last && (
            <time
              className={cn('shrink-0 text-xs text-muted-foreground', canPin && 'md:group-hover:invisible')}
              dateTime={last.created_at}
            >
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
      {canPin && (
        <button
          aria-label={t(chat.pinned ? 'chat.unpin' : 'chat.pin')}
          title={t(chat.pinned ? 'chat.unpin' : 'chat.pin')}
          className={cn(
            buttonClass,
            'absolute right-1.5 top-1.5 bg-muted p-1 text-muted-foreground hover:text-foreground',
            // Под курсором кнопка встаёт на место времени, а на телефоне видна
            // всегда — наводить там нечем, — и место ей оставлено.
            'md:opacity-0 md:focus-visible:opacity-100 md:group-hover:opacity-100',
          )}
          onClick={() => onPin(chat)}
        >
          {chat.pinned ? <PinOff className="h-3.5 w-3.5" /> : <Pin className="h-3.5 w-3.5" />}
        </button>
      )}
    </div>
  );
});
