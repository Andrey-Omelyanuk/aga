import { Clock } from 'lucide-react';
import { useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import {
  filesCaption,
  plainPreview,
  threadHasQuestion,
  threadIsWorking,
  type ChatMessage,
  type ChatThread,
} from '@/models/chat';
import { formatClock, formatDateTime } from '@/utils/dates';
import { MessageFiles } from './MessageFiles';
import { MessageText } from './MessageText';
import { MessageVoice } from './MessageVoice';
import { SecretAnswer } from './SecretAnswer';
import { WorkingDot } from './WorkingDot';
import { isHeard } from './talk';

/** Действия над сообщениями ленты; в чате только для чтения их нет. */
export interface MessageActions {
  /** Ответить; `note` — с чего начать ответ. */
  onReply: (message: ChatMessage, note?: string) => void;
  onStartThread: (message: ChatMessage) => void;
  /** Человек ответил не через поле ввода чата. */
  onAnswered: () => void;
  /** Только в нити: копия сообщения в родительский чат. */
  onToParent?: (message: ChatMessage) => void;
}

export interface MessageItemProps {
  /** Чат или нить, где это сообщение. */
  chatId: number;
  message: ChatMessage;
  author: string;
  /** Имя и время над первой репликой группы. */
  header?: ReactNode;
  /** Сообщение, на которое отвечает это, — если оно в той же ленте. */
  parent?: { author: string; message: ChatMessage };
  /** Имена, упоминания которых в этом сообщении выделяются. */
  names: string[];
  threads: ChatThread[];
  /** Заголовок нити, из которой пришла копия. */
  sourceThread?: string;
  actions?: MessageActions;
  onOpenThread: (originId: number, threadId?: number) => void;
  onJump: (messageId: number) => void;
}

const toolClass =
  'rounded px-2 py-1 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring';

export const threadTitle = (thread: ChatThread, fallback: string) =>
  thread.messages[0]?.title || `${fallback}${thread.id}`;

export function MessageItem({
  chatId,
  message,
  author,
  header,
  parent,
  names,
  threads,
  sourceThread,
  actions,
  onOpenThread,
  onJump,
}: MessageItemProps) {
  const { t } = useTranslation();
  const [showHidden, setShowHidden] = useState(false);
  // На сенсорном экране наведения нет: действия открывает кнопка «⋯».
  const [menuOpen, setMenuOpen] = useState(false);

  const act = (run: (m: ChatMessage) => void) => () => {
    setMenuOpen(false);
    run(message);
  };

  // Подпись, которую сообщение получает без текста, у показанных файлов лишняя.
  const files = message.files ?? [];
  const captionOnly = files.length > 0 && message.body === filesCaption(files);
  const text = captionOnly ? null : <MessageText body={message.body} names={names} />;

  return (
    <div
      id={`msg-${message.id}`}
      data-testid="message"
      data-message-id={message.id}
      data-author={author}
      data-origin={message.origin ?? 'user'}
      className="group/msg relative -mx-2 rounded-md px-2 py-0.5 hover:bg-muted/50"
    >
      {header}
      {message.scheduled && (
        <p data-testid="scheduled" className="flex items-center gap-1 text-xs text-muted-foreground">
          <Clock aria-hidden className="h-3 w-3" />
          {t('chat.scheduled')}
        </p>
      )}
      {message.thread_of_id ? (
        <button
          className="link block max-w-full truncate text-xs"
          title={t('chat.openThread')}
          onClick={() => onOpenThread(message.thread_of_id!, message.report_thread_id)}
        >
          {t('chat.fromThread')}
          {sourceThread ? `: ${sourceThread}` : ''}
        </button>
      ) : null}
      {parent && (
        <button
          className="my-0.5 block max-w-full truncate border-l-2 border-border pl-2 text-left text-xs text-muted-foreground hover:text-foreground"
          onClick={() => onJump(parent.message.id)}
        >
          {parent.author}: {plainPreview(parent.message.body)}
        </button>
      )}

      {message.pending_question ? (
        <div
          data-testid="question"
          className="my-1 rounded-lg border border-warning-border bg-warning-soft px-3 py-2.5"
        >
          <div className="mb-1 text-xs font-medium text-warning">{t('chat.waitsForAnswer')}</div>
          {text}
          {actions &&
            (message.wants_secret ? (
              <SecretAnswer chatId={chatId} questionId={message.id} onAnswered={actions.onAnswered} />
            ) : (
              <Button size="sm" className="mt-2" onClick={act(actions.onReply)}>
                {t('chat.reply')}
              </Button>
            ))}
        </div>
      ) : (
        text
      )}

      {isHeard(message) && <MessageVoice messageId={message.id} />}

      {message.hidden ? (
        <div className="mt-0.5">
          <button
            aria-expanded={showHidden}
            onClick={() => setShowHidden((v) => !v)}
            className="text-xs text-muted-foreground hover:text-foreground"
          >
            {showHidden ? t('chat.hideHidden') : t('chat.showHidden')}
          </button>
          {showHidden && (
            <div className="mt-1 whitespace-pre-wrap break-words border-l-2 border-border pl-3 text-xs text-muted-foreground">
              {message.hidden}
            </div>
          )}
        </div>
      ) : null}

      {files.length > 0 && (
        <MessageFiles
          files={files}
          onRemark={actions && ((time) => actions.onReply(message, `${time} — `))}
        />
      )}

      {threads.length > 0 && (
        <div className="mt-1.5 flex flex-wrap gap-1.5">
          {threads.map((thread) => (
            <button
              key={thread.id}
              data-testid="thread-link"
              onClick={() => onOpenThread(message.id, thread.id)}
              className="inline-flex max-w-full items-center gap-2 rounded-lg border border-border bg-background px-2.5 py-1 text-[13px] hover:bg-muted focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
            >
              <span className="truncate font-medium text-primary">
                {threadTitle(thread, t('chat.threadFallback'))}
              </span>
              {threadIsWorking(thread) && <WorkingDot />}
              {threadHasQuestion(thread) ? (
                <span className="shrink-0 text-warning">{t('chat.waitsForAnswer')}</span>
              ) : (
                <span className="shrink-0 text-muted-foreground">
                  {t('chat.messagesCount', { count: thread.messages.length })}
                </span>
              )}
            </button>
          ))}
        </div>
      )}

      {actions && (
        <>
          <button
            aria-label={t('chat.messageActions')}
            aria-expanded={menuOpen}
            onClick={() => setMenuOpen((v) => !v)}
            className="absolute right-0 top-0 hidden h-8 w-8 items-center justify-center text-muted-foreground [@media(hover:none)]:flex"
          >
            ⋯
          </button>
          <div
            className={cn(
              'absolute right-1 top-0 z-10 flex -translate-y-1/2 items-center rounded-md border border-border bg-background p-0.5 opacity-0 shadow-sm transition-opacity focus-within:opacity-100 group-hover/msg:opacity-100',
              menuOpen ? 'opacity-100 [@media(hover:none)]:top-8' : '[@media(hover:none)]:hidden',
            )}
          >
            <time
              className="px-2 text-xs text-muted-foreground"
              dateTime={message.created_at}
              title={formatDateTime(message.created_at)}
            >
              {formatClock(message.created_at)}
            </time>
            <button className={toolClass} onClick={act(actions.onReply)}>
              {t('chat.reply')}
            </button>
            {!message.thread_of_id && (
              <button className={toolClass} onClick={act(actions.onStartThread)}>
                {t('chat.startThread')}
              </button>
            )}
            {actions.onToParent && (
              <button className={toolClass} onClick={act(actions.onToParent)}>
                {t('chat.toParent')}
              </button>
            )}
          </div>
        </>
      )}
    </div>
  );
}
