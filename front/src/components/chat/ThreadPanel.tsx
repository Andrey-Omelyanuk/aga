import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Field } from '@/components/ui/Field';
import { Textarea } from '@/components/ui/textarea';
import { messageApi, plainPreview, type ChatMessage, type ChatThread } from '@/models/chat';
import { useAction } from '@/utils/useAction';
import { Composer, type ComposerProps } from './Composer';
import { MessageFeed, type FeedUser, type MessageTarget } from './MessageFeed';
import { threadTitle } from './MessageItem';
import { useReply } from './useReply';

/** Сообщение, от которого нить началась (или начнётся). */
export interface ThreadOrigin {
  author: string;
  message: ChatMessage;
}

export interface ThreadPanelProps {
  /** Нет — начинается новая нить от `origin`. */
  thread: ChatThread | null;
  origin: ThreadOrigin | null;
  users: FeedUser[];
  /** Кого ещё можно позвать в чат. */
  invitable: ComposerProps['invitable'];
  shortcuts: ComposerProps['shortcuts'];
  isPrivate?: boolean;
  canWrite: boolean;
  /** Нить открыта по ссылке на это сообщение. */
  jumpTo?: MessageTarget;
  onClose: () => void;
  /** Назад к нити уровнем выше; у нити самого чата его нет. */
  onBack?: () => void;
  /** Открыть вложенную нить: путь от этой нити. */
  onOpenThread: (path: number[]) => void;
  onStartThread: (message: ChatMessage) => void;
  /** Нить создана: её id. */
  onStarted: (threadId: number | undefined) => void;
  onChanged: () => void;
}

/** Нить справа от чата (на узком экране — поверх него): сообщение-источник,
 *  своя лента и своё поле ввода. Вложенная нить открывается здесь же. */
export const ThreadPanel = observer((props: ThreadPanelProps) => {
  const { thread, origin, users, invitable, shortcuts, canWrite, onClose, onBack, onChanged } = props;
  const { t } = useTranslation();
  const { act, busy } = useAction(onChanged);
  const { reply, startReply, cancelReply } = useReply();

  const nameOf = (id: number) =>
    thread?.participants.find((p) => p.id === id)?.name ??
    users.find((u) => u.id === id)?.name ??
    `#${id}`;

  const toParent = (message: ChatMessage) => {
    if (!busy) void act(() => messageApi.toParent(message.id), 'chat.sentToParent', 'chat.sendFailed');
  };

  const quote = origin && (
    <div className="mb-4 border-l-2 border-border pl-3 text-[13px] text-muted-foreground">
      <span className="font-medium text-foreground">{origin.author}</span>
      <div className="line-clamp-3 break-words">{plainPreview(origin.message.body)}</div>
    </div>
  );

  return (
    <aside
      data-testid="thread-panel"
      aria-label={t('chat.thread')}
      className="absolute inset-0 z-30 flex min-w-0 flex-col bg-background lg:static lg:z-auto lg:w-[400px] lg:shrink-0 lg:border-l lg:border-border"
    >
      <header className="flex min-h-14 items-center gap-2 border-b border-border px-4 py-2">
        {onBack && (
          <Button variant="ghost" size="sm" className="-ml-2 px-2" aria-label={t('chat.threadUp')} onClick={onBack}>
            ←
          </Button>
        )}
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-sm font-semibold">
            {thread ? threadTitle(thread, t('chat.threadFallback')) : t('chat.newThread')}
          </h2>
          {thread && <p className="text-xs text-muted-foreground">{t('chat.thread')}</p>}
        </div>
        <Button variant="ghost" size="sm" className="-mr-2 px-2" aria-label={t('chat.closeThread')} onClick={onClose}>
          ✕
        </Button>
      </header>
      {thread ? (
        <>
          <MessageFeed
            feedId={thread.id}
            messages={thread.messages}
            participants={thread.participants}
            users={users}
            threads={thread.threads}
            workers={thread.workers}
            onOpenThread={props.onOpenThread}
            jumpTo={props.jumpTo}
            actions={
              canWrite
                ? {
                    onReply: startReply,
                    onStartThread: props.onStartThread,
                    onAnswered: onChanged,
                    onToParent: toParent,
                  }
                : undefined
            }
            intro={quote}
          />
          {canWrite && (
            <div className="px-4 pb-4">
              <Composer
                key={thread.id}
                chatId={thread.id}
                placeholder={t('chat.threadMessagePlaceholder')}
                participants={thread.participants}
                invitable={invitable}
                shortcuts={shortcuts}
                isPrivate={props.isPrivate}
                replyTo={reply && { author: nameOf(reply.message.author_id), ...reply }}
                onCancelReply={cancelReply}
                onSent={onChanged}
              />
            </div>
          )}
        </>
      ) : (
        <div className="overflow-y-auto p-4">
          {quote}
          {origin && <StartThreadForm messageId={origin.message.id} onStarted={props.onStarted} />}
        </div>
      )}
    </aside>
  );
});

function StartThreadForm({
  messageId,
  onStarted,
}: {
  messageId: number;
  onStarted: (threadId: number | undefined) => void;
}) {
  const { t } = useTranslation();
  const { act, busy } = useAction();
  const [title, setTitle] = useState('');
  const [body, setBody] = useState('');

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!title.trim() || busy) return;
    await act(
      async () => {
        const started = await messageApi.startThread(messageId, title.trim(), body);
        onStarted(started.data?.chat?.id);
      },
      null,
      'chat.sendFailed',
    );
  };

  return (
    <form className="space-y-2" onSubmit={(e) => void submit(e)}>
      <Field autoFocus label={t('chat.threadTitlePlaceholder')} value={title} onChange={setTitle} />
      <Textarea
        rows={3}
        placeholder={t('chat.firstMessagePlaceholder')}
        aria-label={t('chat.firstMessagePlaceholder')}
        value={body}
        onChange={(e) => setBody(e.target.value)}
      />
      <Button type="submit" size="sm" disabled={!title.trim() || busy}>
        {t('chat.start')}
      </Button>
    </form>
  );
}
