import { observer } from 'mobx-react-lite';
import { addressUrl } from '@/models/files';
import { createContext, useContext, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Chat, ChatMessage, ChatParticipant, ChatThread, messageApi } from '@/models/chat';
import { formatTime } from '@/utils/dates';
import { Artifacts } from './Artifacts';
import { UserName } from '@/components/core/UserName';
import { Button } from '@/components/ui/button';
import { toaster } from '@/utils/toaster';
import me from '@/services/me';

export interface MessageListProps {
  chat: Chat;
  /** Перезагрузить деталь чата после действия (начата нить, отправлено в
   *  нить или в родителя). */
  onChanged?: () => void;
  /** Все пользователи: имя автора, который не участник чата (например, написал
   *  в чужую нить), берётся отсюда — иначе в ленте был бы `#id`. */
  users?: { id: number; name: string; kind?: string }[];
}

const UsersContext = createContext<{ id: number; name: string; kind?: string }[]>([]);

/** Найти цепочку нитей (сверху вниз) до нити, начатой от сообщения originId.
 *  Возвращает id всех нитей-предков и самой нити — их надо раскрыть. */
function findThreadPath(threads: ChatThread[], originId: number): number[] | null {
  for (const t of threads) {
    if (t.start_message_id === originId) return [t.id];
    const nested = findThreadPath(t.threads, originId);
    if (nested) return [t.id, ...nested];
  }
  return null;
}

export const MessageList = observer((props: MessageListProps) => {
  const { chat, onChanged, users = [] } = props;
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [startFor, setStartFor] = useState<number | null>(null);
  const [replyFor, setReplyFor] = useState<number | null>(null);

  const toggle = (id: number) => {
    const next = new Set(expanded);
    if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    setExpanded(next);
  };

  const openThreadAt = (originId: number) => {
    document.getElementById(`msg-${originId}`)?.scrollIntoView?.({ block: 'center' });
    const path = findThreadPath(chat.threads, originId);
    if (path) {
      const next = new Set(expanded);
      for (const id of path) next.add(id);
      setExpanded(next);
    }
  };

  const reload = () => {
    if (onChanged) onChanged();
  };

  if (chat.messages.length === 0) {
    return <div className="py-16 text-center text-muted-foreground">{t('chat.noMessages')}</div>;
  }
  return (
    <UsersContext.Provider value={users}>
      <div>
        {chat.messages.map((msg) => (
          <div key={msg.id} id={`msg-${msg.id}`}>
            <MessageRow
              participants={chat.participants}
              message={msg}
              onStart={() => setStartFor(startFor === msg.id ? null : msg.id)}
              onReply={() => setReplyFor(replyFor === msg.id ? null : msg.id)}
              onOpenThread={() => (msg.thread_of_id ? openThreadAt(msg.thread_of_id) : undefined)}
            />
            {startFor === msg.id && (
              <StartThreadForm
                messageId={msg.id}
                onDone={() => {
                  setStartFor(null);
                  reload();
                }}
                onCancel={() => setStartFor(null)}
              />
            )}
            {replyFor === msg.id && (
              <ReplyForm
                chatId={chat.id}
                message={msg}
                onDone={() => {
                  setReplyFor(null);
                  reload();
                }}
                onCancel={() => setReplyFor(null)}
              />
            )}
            <Threads
              threads={chat.threads}
              originId={msg.id}
              expanded={expanded}
              onToggle={toggle}
              onChanged={reload}
            />
          </div>
        ))}
      </div>
    </UsersContext.Provider>
  );
});

interface MessageRowProps {
  participants: ChatParticipant[];
  message: ChatMessage;
  onStart: () => void;
  /** «Ответить» — сообщение с parent_id на это (резолвит pending-вопрос агента). */
  onReply: () => void;
  /** У сообщений нити — отправка копии в родительский чат. */
  onToParent?: () => void;
  /** У копии нити в родителе — раскрытие нити у сообщения-источника. */
  onOpenThread?: () => void;
}

const MessageRow = observer(
  ({ participants, message, onStart, onReply, onToParent, onOpenThread }: MessageRowProps) => {
    const { t } = useTranslation();
    // Своё сообщение — справа: сравниваем автора с текущим пользователем
    // (раньше сравнивалось с id чата — сторона выбиралась случайно).
    const isUser = me.user != null && message.author_id === me.user.id;
    const users = useContext(UsersContext);
    const authorUser =
      participants.find((p) => p.id === message.author_id) ??
      users.find((u) => u.id === message.author_id);
    const author = authorUser?.name ?? `#${message.author_id}`;
    const [showHidden, setShowHidden] = useState(false);

    return (
      <div
        className={`mb-3 flex ${isUser ? 'justify-end' : 'justify-start'}`}
        data-testid="message"
        data-message-id={message.id}
        data-author={author}
        data-origin={message.origin ?? 'user'}
      >
        <div className="max-w-[70%]">
          <div
            className={`rounded-xl px-3.5 py-2.5 text-sm whitespace-pre-wrap break-words ${
              isUser ? 'bg-primary text-primary-foreground' : 'bg-muted text-foreground'
            }`}
          >
            {message.body}
            {message.share_of_id ? ` · ${t('chat.sharePrefix')}${message.share_of_id}` : ''}
          </div>
          <div className="mt-0.5 text-[11px] text-muted-foreground">
            <UserName name={author} kind={authorUser?.kind} /> · {formatTime(message.created_at)}
          </div>
          <div className="mt-0.5 flex items-center gap-2 text-[11px]">
            {message.thread_of_id ? (
              <button onClick={onOpenThread} className="link" title={t('chat.openThread')}>
                {t('chat.fromThread')}{message.thread_of_id}
              </button>
            ) : (
              <button onClick={onStart} className="text-muted-foreground hover:text-foreground">
                ↳ {t('chat.startThread')}
              </button>
            )}
            <button onClick={onReply} className="text-muted-foreground hover:text-foreground">
              ↩ {t('chat.reply')}
            </button>
            {onToParent ? (
              <button onClick={onToParent} className="text-muted-foreground hover:text-foreground">
                → {t('chat.toParent')}
              </button>
            ) : null}
          </div>
          {message.hidden ? (
            <div className="mt-0.5">
              <button
                onClick={() => setShowHidden((v) => !v)}
                className="text-[11px] text-muted-foreground hover:text-foreground"
              >
                {showHidden ? t('chat.hideHidden') : t('chat.showHidden')}
              </button>
              {showHidden && (
                <div className="mt-1 whitespace-pre-wrap break-words rounded-md border border-dashed border-input bg-muted/40 px-2.5 py-1.5 text-xs text-muted-foreground">
                  {message.hidden}
                </div>
              )}
            </div>
          ) : null}
          <Artifacts items={message.artifacts} />
          {message.files?.map((f) => (
            <a
              key={f.address}
              data-testid="message-file"
              className="link mt-1 block text-xs"
              href={addressUrl(f.address)}
              target="_blank"
              rel="noreferrer"
            >
              📎 {f.name}
            </a>
          ))}
        </div>
      </div>
    );
  },
);

interface StartThreadFormProps {
  messageId: number;
  onDone: () => void;
  onCancel: () => void;
}

const StartThreadForm = observer(({ messageId, onDone, onCancel }: StartThreadFormProps) => {
  const { t } = useTranslation();
  const [title, setTitle] = useState('');
  const [body, setBody] = useState('');
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    if (!title.trim() || busy) return;
    setBusy(true);
    try {
      await messageApi.startThread(messageId, title.trim(), body);
      onDone();
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mb-3 ml-6 rounded-lg border border-border bg-muted/40 p-2.5">
      <input
        className="mb-1.5 w-full rounded-md border border-input px-2.5 py-1.5 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
        placeholder={t('chat.threadTitlePlaceholder')}
        value={title}
        onChange={(e) => setTitle(e.target.value)}
      />
      <textarea
        className="mb-1.5 min-h-[44px] w-full resize-none rounded-md border border-input px-2.5 py-1.5 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
        placeholder={t('chat.firstMessagePlaceholder')}
        rows={2}
        value={body}
        onChange={(e) => setBody(e.target.value)}
      />
      <div className="flex gap-2">
        <Button size="sm" onClick={submit}>
          {t('chat.start')}
        </Button>
        <Button variant="ghost" size="sm" onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
    </div>
  );
});

interface ThreadsProps {
  threads: ChatThread[];
  originId: number;
  expanded: Set<number>;
  onToggle: (id: number) => void;
  onChanged: () => void;
}

interface ReplyFormProps {
  chatId: number;
  message: ChatMessage;
  onDone: () => void;
  onCancel: () => void;
}

/** Ответ на сообщение: обычное сообщение чата с `parent_id` на источник. Для
 *  вопроса агента это и есть механизм human-in-the-loop (рантайм закроет
 *  pending-запрос и продолжит агента). */
const ReplyForm = observer(({ chatId, message, onDone, onCancel }: ReplyFormProps) => {
  const { t } = useTranslation();
  const [body, setBody] = useState('');
  const [busy, setBusy] = useState(false);

  const submit = async () => {
    const text = body.trim();
    if (!text || busy) return;
    setBusy(true);
    try {
      await messageApi.send(chatId, text, message.id);
      onDone();
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mb-3 ml-6 rounded-lg border border-border bg-muted/40 p-2.5">
      <div className="mb-1.5 truncate text-xs text-muted-foreground" title={message.body}>
        {t('chat.replyTo')}{message.id}: {message.body}
      </div>
      <textarea
        className="mb-1.5 min-h-[44px] w-full resize-none rounded-md border border-input px-2.5 py-1.5 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
        placeholder={t('chat.replyPlaceholder')}
        rows={2}
        value={body}
        onChange={(e) => setBody(e.target.value)}
      />
      <div className="flex gap-2">
        <Button size="sm" onClick={submit}>
          {t('chat.send')}
        </Button>
        <Button variant="ghost" size="sm" onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
    </div>
  );
});

/** Начатые от сообщения originId нити, свёрнутые по умолчанию. */
const Threads = observer(({ threads, originId, expanded, onToggle, onChanged }: ThreadsProps) => {
  const items = threads.filter((t) => t.start_message_id === originId);
  if (items.length === 0) return null;
  return (
    <div className="mb-3 ml-6 border-l-2 border-border pl-3">
      {items.map((t) => (
        <ThreadEntry
          key={t.id}
          thread={t}
          open={expanded.has(t.id)}
          onToggle={() => onToggle(t.id)}
          onChanged={onChanged}
        />
      ))}
    </div>
  );
});

interface ThreadEntryProps {
  thread: ChatThread;
  open: boolean;
  onToggle: () => void;
  onChanged: () => void;
}

const ThreadEntry = observer(({ thread, open, onToggle, onChanged }: ThreadEntryProps) => {
  const { t } = useTranslation();
  const title = thread.messages[0]?.title || `${t('chat.threadFallback')}${thread.id}`;
  return (
    <div className="mb-2">
      <button
        onClick={onToggle}
        className="text-left text-xs text-muted-foreground hover:text-foreground"
        title={title}
      >
        {open ? '▾' : '▸'} {title}
      </button>
      {open && <ThreadBody thread={thread} onChanged={onChanged} />}
    </div>
  );
});

interface ThreadBodyProps {
  thread: ChatThread;
  onChanged: () => void;
}

/** Раскрытая нить: свои сообщения (с началом вложенной нити и отправкой в
 *  родителя), ввод обычного сообщения и вложенные нити — рекурсивно. */
const ThreadBody = observer(({ thread, onChanged }: ThreadBodyProps) => {
  const { t } = useTranslation();
  const [draft, setDraft] = useState('');
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [startFor, setStartFor] = useState<number | null>(null);
  const [replyFor, setReplyFor] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  // Черновик очищается только после успешной отправки; повторный клик во
  // время запроса (отправка, «в родителя») дубль не создаёт.
  const send = async () => {
    const body = draft.trim();
    if (!body || busy) return;
    setBusy(true);
    try {
      await messageApi.send(thread.id, body);
      setDraft('');
      onChanged();
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setBusy(false);
    }
  };

  const toParent = async (messageId: number) => {
    if (busy) return;
    setBusy(true);
    try {
      await messageApi.toParent(messageId);
      onChanged();
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setBusy(false);
    }
  };

  const toggle = (id: number) => {
    const next = new Set(expanded);
    if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    setExpanded(next);
  };

  const openNestedAt = (originId: number) => {
    document.getElementById(`msg-${originId}`)?.scrollIntoView?.({ block: 'center' });
    const path = findThreadPath(thread.threads, originId);
    if (path) {
      const next = new Set(expanded);
      for (const id of path) next.add(id);
      setExpanded(next);
    }
  };

  const reload = () => {
    setStartFor(null);
    onChanged();
  };

  return (
    <div className="mt-1 rounded-lg border border-border bg-background p-2.5">
      {thread.messages.map((m) => (
        <div key={m.id} id={`msg-${m.id}`}>
          <MessageRow
            participants={thread.participants}
            message={m}
            onStart={() => setStartFor(startFor === m.id ? null : m.id)}
            onReply={() => setReplyFor(replyFor === m.id ? null : m.id)}
            onToParent={() => toParent(m.id)}
            onOpenThread={() => (m.thread_of_id ? openNestedAt(m.thread_of_id) : undefined)}
          />
          {startFor === m.id && (
            <StartThreadForm
              messageId={m.id}
              onDone={reload}
              onCancel={() => setStartFor(null)}
            />
          )}
          {replyFor === m.id && (
            <ReplyForm
              chatId={thread.id}
              message={m}
              onDone={() => {
                setReplyFor(null);
                onChanged();
              }}
              onCancel={() => setReplyFor(null)}
            />
          )}
          <Threads
            threads={thread.threads}
            originId={m.id}
            expanded={expanded}
            onToggle={toggle}
            onChanged={onChanged}
          />
        </div>
      ))}
      <div className="mt-2 flex gap-2">
        <input
          className="min-h-[36px] flex-1 rounded-md border border-input px-2.5 py-1.5 text-base md:text-sm bg-transparent outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
          placeholder={t('chat.threadMessagePlaceholder')}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') void send();
          }}
        />
        <Button size="sm" onClick={send}>
          {t('chat.send')}
        </Button>
      </div>
    </div>
  );
});