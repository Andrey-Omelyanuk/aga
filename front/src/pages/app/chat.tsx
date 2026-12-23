import { observer } from 'mobx-react-lite';
import { useCallback, useContext, useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate, useParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { EmptyState } from '@/components/ui/tabs';
import { ChatHeader } from '@/components/chat/ChatHeader';
import { Composer } from '@/components/chat/Composer';
import { MessageFeed } from '@/components/chat/MessageFeed';
import { ThreadPanel, type ThreadOrigin } from '@/components/chat/ThreadPanel';
import {
  Chat,
  chatApi,
  collectThreadIds,
  lastMessageId,
  loadChatDetail,
  threadAt,
  type ChatMessage,
} from '@/models/chat';
import { Shortcut } from '@/models/project';
import { User } from '@/models/core';
import { AppContext } from '@/store-hooks';
import { useQuery } from '@/utils/mobx';
import pub_sub from '@/services/pub-sub';
import { throttle } from '@/utils/throttle';

/** Открытая справа нить: путь id от корня чата; `draftFrom` — сообщение, от
 *  которого человек начинает новую нить (на уровне `path`). */
interface OpenThread {
  path: number[];
  draftFrom: ChatMessage | null;
}

const ChatPage = observer(() => {
  const { id } = useParams();
  const navigate = useNavigate();
  const { search } = useLocation();
  const { t } = useTranslation();
  const projects = useContext(AppContext)?.activeProject.options?.items ?? [];
  const [currentChat, setCurrentChat] = useState<Chat | null>(null);
  const currentChatRef = useRef<Chat | null>(null);
  currentChatRef.current = currentChat;
  const [replyTo, setReplyTo] = useState<ChatMessage | null>(null);
  const [openThread, setOpenThread] = useState<OpenThread | null>(null);

  const chatId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  // Открытый сейчас чат: ответы запросов, начатых в другом чате, не должны
  // подменить открытый (переключение чата во время загрузки/отправки).
  const chatIdRef = useRef<number | null>(chatId);
  chatIdRef.current = chatId;

  const [shortcuts] = useQuery(Shortcut, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });

  const reload = useCallback(async () => {
    if (chatId === null) return;
    try {
      const chat = await loadChatDetail(chatId);
      if (chatIdRef.current === chatId) setCurrentChat(chat);
    } catch {
      // Чат остаётся прежним: перечитает следующее событие.
    }
  }, [chatId]);

  // Текущий чат: GET /chats/:id. Обновления — по websocket (centrifuge,
  // общий канал common): на событие нового сообщения перезагружаем деталь
  // открытого чата и список чатов. Опроса по таймеру больше нет.
  useEffect(() => {
    setReplyTo(null);
    setOpenThread(null);
    setCurrentChat(null);
    if (chatId === null) return;
    void reload();
    // Всплеск событий (агент публикует шаги один за другим) — не по запросу на
    // событие: первое перезагружает сразу, остальные в окне — одним повтором.
    const reloadDetail = throttle(() => void reload(), 500);
    const unsubscribe = pub_sub.on_message((data: any) => {
      // Событие приходит и для самих нитей (их id — тоже чаты): перезагружаем
      // открытый чат, если сообщение появилось в нём или в одной из его нитей.
      const threadIds = collectThreadIds(currentChatRef.current?.threads ?? []);
      if (data?.chat_id === chatId || threadIds.includes(data?.chat_id)) reloadDetail();
    });
    return () => {
      reloadDetail.cancel();
      unsubscribe();
    };
  }, [chatId, reload]);

  // Показанное прочитано — но только пока вкладка видна: пришедшее в фоне
  // отметится, когда человек вернётся.
  const lastId = currentChat ? lastMessageId(currentChat.messages, currentChat.threads) : 0;
  useEffect(() => {
    if (!currentChat || !lastId) return;
    let done = false;
    const mark = () => {
      if (done || document.visibilityState === 'hidden') return;
      done = true;
      chatApi
        .markRead(currentChat.id, lastId)
        .then(() => {
          currentChat.unread = 0;
        })
        .catch(() => {});
    };
    mark();
    document.addEventListener('visibilitychange', mark);
    return () => document.removeEventListener('visibilitychange', mark);
  }, [currentChat, lastId]);

  if (!currentChat) {
    return (
      <EmptyState>
        <p>{chatId === null ? t('chat.selectOrNewSession') : t('common.loading')}</p>
      </EmptyState>
    );
  }

  const canWrite = currentChat.can_write !== false && currentChat.state === 'OPEN';
  const project = projects.find((p) => p.id === currentChat.project_id);
  const readOnlyReason =
    currentChat.state !== 'OPEN'
      ? t('chat.closedReadOnly')
      : project?.frozen
        ? t('sessions.projectFrozen')
        : t('chat.readOnly');

  const nameOf = (userId: number) =>
    currentChat.participants.find((p) => p.id === userId)?.name ??
    users.items.find((u) => u.id === userId)?.name ??
    `#${userId}`;

  // Открытая нить и сообщение, от которого она началась (в родителе).
  const path = openThread?.path ?? [];
  const draftFrom = openThread?.draftFrom ?? null;
  const thread = path.length > 0 && !draftFrom ? threadAt(currentChat.threads, path) : null;
  const parentMessages =
    path.length > 1
      ? (threadAt(currentChat.threads, path.slice(0, -1))?.messages ?? [])
      : currentChat.messages;
  const originMessage =
    draftFrom ?? parentMessages.find((m) => m.id === thread?.start_message_id) ?? null;
  const origin: ThreadOrigin | null = originMessage && {
    author: nameOf(originMessage.author_id),
    message: originMessage,
  };

  const back = draftFrom
    ? path.length > 0
      ? () => setOpenThread({ path, draftFrom: null })
      : undefined
    : path.length > 1
      ? () => setOpenThread({ path: path.slice(0, -1), draftFrom: null })
      : undefined;

  return (
    <div className="relative flex h-full bg-background">
      <section className="flex min-w-0 flex-1 flex-col">
        <ChatHeader
          chat={currentChat}
          projectName={project?.name}
          onBack={() => navigate({ pathname: '/chat', search })}
          onChanged={() => void reload()}
        />
        <MessageFeed
          feedId={currentChat.id}
          messages={currentChat.messages}
          participants={currentChat.participants}
          users={users.items}
          threads={currentChat.threads}
          workers={currentChat.workers}
          onOpenThread={(next) => setOpenThread({ path: next, draftFrom: null })}
          actions={
            canWrite
              ? {
                  onReply: setReplyTo,
                  onStartThread: (m) => setOpenThread({ path: [], draftFrom: m }),
                }
              : undefined
          }
        />
        <div className="px-4 pb-4">
          {canWrite ? (
            <Composer
              key={currentChat.id}
              chatId={currentChat.id}
              placeholder={t('chat.messagePlaceholder')}
              participants={currentChat.participants}
              users={users.items}
              shortcuts={shortcuts.items}
              replyTo={replyTo && { author: nameOf(replyTo.author_id), message: replyTo }}
              onCancelReply={() => setReplyTo(null)}
              onSent={() => void reload()}
              hint
            />
          ) : (
            <p
              data-testid="read-only"
              className="mx-auto max-w-[720px] rounded-xl bg-muted px-3 py-2.5 text-center text-sm text-muted-foreground"
            >
              {readOnlyReason}
            </p>
          )}
        </div>
      </section>
      {(thread || draftFrom) && (
        <ThreadPanel
          key={draftFrom ? `new-${draftFrom.id}` : thread!.id}
          thread={thread}
          origin={origin}
          users={users.items}
          shortcuts={shortcuts.items}
          canWrite={canWrite && (!thread || thread.state === 'OPEN')}
          onClose={() => setOpenThread(null)}
          onBack={back}
          onOpenThread={(next) => setOpenThread({ path: [...path, ...next], draftFrom: null })}
          onStartThread={(m) => setOpenThread({ path, draftFrom: m })}
          onStarted={(threadId) => {
            void reload().then(() =>
              setOpenThread(threadId ? { path: [...path, threadId], draftFrom: null } : null),
            );
          }}
          onChanged={() => void reload()}
        />
      )}
    </div>
  );
});

export default ChatPage;
