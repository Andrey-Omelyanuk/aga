import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Chat } from '@/models/chat';
import { cn } from '@/lib/utils';

export interface ChatListProps {
  chats: Chat[];
  currentId: number | null;
  onSelect: (id: number) => void;
  /** Свёрнутый сайдбар: только иконки чатов с подсказкой-заголовком. */
  compact?: boolean;
}

function ChatBubbleIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
    </svg>
  );
}

export const ChatList = observer((props: ChatListProps) => {
  const { t } = useTranslation();
  const { chats, currentId, onSelect, compact = false } = props;
  const label = (chat: Chat) => chat.title || `${t('chat.sessionNumber')}${chat.id}`;

  return (
    <div className={cn('flex-1 overflow-y-auto', compact ? 'p-1.5' : 'p-2')}>
      {chats.map((chat) => (
        <button
          key={chat.id}
          title={compact ? label(chat) : undefined}
          className={cn(
            'mb-1 w-full cursor-pointer rounded-md text-left transition-colors',
            compact ? 'flex items-center justify-center p-2.5' : 'p-2.5',
            currentId === chat.id ? 'bg-muted' : 'hover:bg-muted/50',
          )}
          onClick={() => onSelect(chat.id)}
        >
          {compact ? (
            <ChatBubbleIcon />
          ) : (
            <>
              <div className="text-[13px] text-foreground">{label(chat)}</div>
              <div className="text-[11px] text-muted-foreground">{chat.state}</div>
            </>
          )}
        </button>
      ))}
    </div>
  );
});
