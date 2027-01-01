import { observer } from 'mobx-react-lite';
import { useContext, useEffect, useRef, useState } from 'react';
import { Navigate, useLocation, useNavigate, useParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { EmptyState } from '@/components/ui/tabs';
import { ChatHeader } from '@/components/chat/ChatHeader';
import { Composer } from '@/components/chat/Composer';
import { MessageFeed, type MessageTarget } from '@/components/chat/MessageFeed';
import { ThreadPanel, type ThreadOrigin } from '@/components/chat/ThreadPanel';
import { useReply } from '@/components/chat/useReply';
import { useTalk } from '@/components/chat/talk';
import { PlansPanel } from '@/components/plan/PlansPanel';
import { usePlans } from '@/components/plan/usePlans';
import { PanelSection } from '@/components/core/PanelSection';
import { TaskCard } from '@/components/schedule/TaskCard';
import {
  addMessage,
  chatApi,
  findChat,
  findMessagePath,
  lastMessageId,
  loadChatDetail,
  pathToThread,
  threadAt,
  type Chat,
  type ChatMessage,
  type ReadOnly,
} from '@/models/chat';
import { Shortcut } from '@/models/project';
import { User } from '@/models/core';
import { AppContext } from '@/store-hooks';
import { useQuery } from '@/utils/mobx';
import { useLoad } from '@/utils/useLoad';
import pub_sub from '@/services/pub-sub';
import { throttle } from '@/utils/throttle';

/** Адрес сообщения в чате: `/chat/7#msg-15`. */
const MESSAGE_HASH = /^#msg-(\d+)$/;

/** Что сказать вместо поля ввода. */
const READ_ONLY: Record<ReadOnly, string> = {
  archived: 'chat.readOnlyArchived',
  project_frozen: 'sessions.projectFrozen',
  chat_frozen: 'chat.readOnlyFrozen',
  deactivated: 'chat.readOnlyDeactivated',
  not_in_team: 'chat.readOnlyNotInTeam',
  not_invited: 'chat.readOnlyNotInvited',
};

/** Ядро ответило, что чата нет. */
const isNotFound = (e: unknown) =>
  (e as { response?: { status?: number } })?.response?.status === 404;

/** Открытая справа нить: путь id от корня чата; `draftFrom` — сообщение, от
 *  которого человек начинает новую нить (на уровне `path`). */
interface OpenThread {
  path: number[];
  draftFrom: ChatMessage | null;
  /** Открыто по ссылке на сообщение; пустой `path` — оно в самом чате. */
  jumpTo?: MessageTarget;
}

const ChatPage = observer(() => {
  const { id } = useParams();
  const navigate = useNavigate();
  const { pathname, search, hash } = useLocation();
  const { t } = useTranslation();
  const projects = useContext(AppContext)?.activeProject.options?.items ?? [];
  const { reply, startReply, cancelReply } = useReply();
  const [openThread, setOpenThread] = useState<OpenThread | null>(null);
  const [plansOpen, setPlansOpen] = useState(false);

  const chatId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  const { data, reload } = useLoad(async () => {
    if (chatId === null) return null;
    return loadChatDetail(chatId).catch((e) => {
      if (isNotFound(e)) return 'gone' as const;
      throw e;
    });
  }, [chatId]);
  const currentChat = data === 'gone' ? null : data;
  const plans = usePlans(chatId === null ? null : { chat: chatId });
  useTalk(currentChat);
  const currentChatRef = useRef<Chat | null>(null);
  currentChatRef.current = currentChat;

  const [shortcuts] = useQuery(Shortcut, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });

  // Обновления — по websocket (centrifuge, общий канал common), без опроса по
  // таймеру: сообщение несёт само событие, остальное перечитываем.
  useEffect(() => {
    cancelReply();
    setOpenThread(null);
    setPlansOpen(false);
    if (chatId === null) return;
    // Всплеск событий — не по запросу на событие: первое перезагружает сразу,
    // остальные в окне — одним повтором.
    const reloadDetail = throttle(() => void reload(), 500);
    const unsubscribe = pub_sub.on_event((event) => {
      if (event.type === 'connected') return reloadDetail();
      // Планы — не часть чата, их перечитывает `usePlans`.
      if (event.type === 'chat' && event.action === 'plan_changed') return;
      // Событие приходит и из нитей: они — тоже чаты.
      const chat = currentChatRef.current && findChat(currentChatRef.current, event.chat_id);
      if (!chat && event.chat_id !== chatId) return;
      const shown = !!chat && event.type === 'message' && addMessage(chat, event.message);
      if (!shown) reloadDetail();
    });
    return () => {
      reloadDetail.cancel();
      unsubscribe();
    };
  }, [chatId, reload, cancelReply]);

  // Ссылка на сообщение: открыть его нить и показать его. Якорь из адреса сразу
  // убираем: иначе вторая ссылка на то же сообщение ничего бы не сделала.
  const target = MESSAGE_HASH.exec(hash)?.[1];
  useEffect(() => {
    if (!target || !currentChat || currentChat.id !== chatId) return;
    const messageId = Number(target);
    const path = findMessagePath(currentChat, messageId);
    if (path) setOpenThread({ path, draftFrom: null, jumpTo: { messageId } });
    setPlansOpen(false);
    navigate({ pathname, search }, { replace: true });
  }, [target, currentChat, chatId, navigate, pathname, search]);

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

  // Чат удалили (сам человек или кто-то другой, пока он открыт) — к списку.
  if (data === 'gone') return <Navigate to={{ pathname: '/chat', search }} replace />;

  if (!currentChat) {
    return (
      <EmptyState>
        <p>{chatId === null ? t('chat.selectOrNewSession') : t('common.loading')}</p>
      </EmptyState>
    );
  }

  const readOnly = currentChat.read_only;
  const canWrite = readOnly === null;
  const tasks = currentChat.scheduled ?? [];
  const project = projects.find((p) => p.id === currentChat.project_id);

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

  // Назад: из начатой нити — туда, где её начали, из открытой — уровнем выше.
  const up = draftFrom ? path : path.slice(0, -1);
  const back = up.length > 0 ? () => setOpenThread({ path: up, draftFrom: null }) : undefined;

  return (
    <div className="relative flex h-full bg-background">
      <section className="flex min-w-0 flex-1 flex-col">
        <ChatHeader
          chat={currentChat}
          projectName={project?.name}
          onBack={() => navigate({ pathname: '/chat', search })}
          openPlans={plans.data?.filter((plan) => plan.state === 'open').length ?? 0}
          onPlans={() => setPlansOpen(true)}
          onTasks={() => {
            // Открытая нить занимает место задач.
            setOpenThread(null);
            setPlansOpen(true);
          }}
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
          jumpTo={path.length === 0 ? openThread?.jumpTo : undefined}
          actions={
            canWrite
              ? {
                  onReply: startReply,
                  onStartThread: (m) => setOpenThread({ path: [], draftFrom: m }),
                  onAnswered: () => void reload(),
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
              invitable={currentChat.invitable}
              shortcuts={shortcuts.items}
              isPrivate={currentChat.is_private}
              replyTo={reply && { author: nameOf(reply.message.author_id), ...reply }}
              onCancelReply={cancelReply}
              onSent={() => void reload()}
              duty={currentChat.duty}
              hint
            />
          ) : (
            <p
              data-testid="read-only"
              className="mx-auto max-w-[720px] rounded-xl bg-muted px-3 py-2.5 text-center text-sm text-muted-foreground"
            >
              {t(READ_ONLY[readOnly], { name: nameOf(currentChat.created_by_id) })}
            </p>
          )}
        </div>
      </section>
      {thread || draftFrom ? (
        <ThreadPanel
          key={draftFrom ? `new-${draftFrom.id}` : thread!.id}
          thread={thread}
          origin={origin}
          users={users.items}
          invitable={currentChat.invitable}
          shortcuts={shortcuts.items}
          isPrivate={currentChat.is_private}
          canWrite={canWrite && (!thread || thread.state === 'OPEN')}
          jumpTo={openThread?.jumpTo}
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
      ) : (
        <PlansPanel
          plans={plans}
          open={plansOpen}
          onClose={() => setPlansOpen(false)}
          onChanged={() => void plans.reload()}
        >
          {tasks.length > 0 && (
            <PanelSection title={t('schedule.title')}>
              {tasks.map((task) => (
                <TaskCard
                  key={task.id}
                  task={task}
                  canCancel={canWrite}
                  onOpenThread={() => {
                    const path = pathToThread(currentChat.threads, task.chat_id);
                    if (path) setOpenThread({ path, draftFrom: null });
                  }}
                  onChanged={() => void reload()}
                />
              ))}
            </PanelSection>
          )}
        </PlansPanel>
      )}
    </div>
  );
});

export default ChatPage;
