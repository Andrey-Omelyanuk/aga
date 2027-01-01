import { observer } from 'mobx-react-lite';
import { useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { UserName } from '@/components/core/UserName';
import {
  buildFeed,
  COMMON_ADDRESSES,
  type ChatMessage,
  type ChatParticipant,
  type ChatThread,
  findThreadPath,
  pathToThread,
  threadAt,
  writtenByPerson,
} from '@/models/chat';
import me from '@/services/me';
import { daysAgo, formatClock, formatDateTime, formatDay } from '@/utils/dates';
import { Avatar } from './Avatar';
import { MessageItem, threadTitle, type MessageActions } from './MessageItem';
import { StepsBlock } from './StepsBlock';
import { WorkingDot } from './WorkingDot';

/** Насколько близко к низу лента считается прокрученной до конца. */
const BOTTOM_PX = 80;

export interface FeedUser {
  id: number;
  name: string;
  kind?: string;
}

/** Объект, а не id: повторный переход к тому же сообщению — новый объект. */
export interface MessageTarget {
  messageId: number;
}

export interface MessageFeedProps {
  /** Чат или нить ленты: сменился — лента открывается с конца. */
  feedId: number;
  messages: ChatMessage[];
  participants: ChatParticipant[];
  /** Все пользователи: автор мог выйти из чата — без них в ленте был бы `#id`. */
  users?: FeedUser[];
  threads: ChatThread[];
  workers?: ChatParticipant[];
  /** Нет — лента только для чтения. */
  actions?: MessageActions;
  onOpenThread: (path: number[]) => void;
  /** Показать это сообщение: лента открыта по ссылке на него. */
  jumpTo?: MessageTarget;
  /** Перед первым сообщением: источник нити. */
  intro?: ReactNode;
}

/** Лента сообщений: одна колонка, реплики сгруппированы по автору и дню, шаги
 *  агентов свёрнуты. Открывается с конца и держится низа, пока человек сам не
 *  прокрутил вверх, — тогда о новом говорит кнопка. */
export const MessageFeed = observer((props: MessageFeedProps) => {
  const { feedId, messages, participants, users = [], threads, workers = [], actions, intro, jumpTo } = props;
  const { t } = useTranslation();
  const scroller = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  const seen = useRef<{ feed: number; last: number } | null>(null);
  const [hasNew, setHasNew] = useState(false);

  const last = messages[messages.length - 1];
  const lastId = last?.id ?? 0;
  const lastIsOwn = !!last && last.author_id === me.user?.id && last.origin !== 'agent';
  const workerNames = workers.map((w) => w.name).join(', ');

  const toBottom = () => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
    atBottom.current = true;
    setHasNew(false);
  };

  useLayoutEffect(() => {
    const before = seen.current;
    seen.current = { feed: feedId, last: lastId };
    if (!before || before.feed !== feedId || atBottom.current || lastIsOwn) toBottom();
    else if (lastId > before.last) setHasNew(true);
  }, [feedId, lastId, lastIsOwn, workerNames]);

  // Поле ввода выросло, открылась клавиатура или загрузилась картинка — низ ленты
  // остаётся виден.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      if (atBottom.current) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    if (content.current) observer.observe(content.current);
    return () => observer.disconnect();
  }, []);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < BOTTOM_PX;
    if (atBottom.current) setHasNew(false);
  };

  // Упоминание — только имя участника чата: кого позвать нельзя, того `@имя` не
  // зовёт, и выделять его нечего. Имена — одной строкой в зависимости: списки
  // обновляются на каждое событие, а перерисовывать markdown всех реплик ради
  // тех же имён незачем.
  const nameKey = participants.map((u) => u.name).join('\n');
  const names = useMemo(() => nameKey.split('\n').filter(Boolean), [nameKey]);
  // `@team` и `@here` обращаются к людям, только когда их написал человек; у агента
  // и в сообщении по расписанию это обычный текст.
  const namesOfPerson = useMemo(() => [...names, ...COMMON_ADDRESSES], [names]);

  const userOf = (id: number): FeedUser =>
    participants.find((p) => p.id === id) ??
    users.find((u) => u.id === id) ?? { id, name: `#${id}` };

  const jump = (messageId: number) => {
    const el = scroller.current?.querySelector<HTMLElement>(`#msg-${messageId}`);
    el?.scrollIntoView?.({ block: 'center' });
    el?.animate?.([{ backgroundColor: 'hsl(var(--primary-soft))' }, {}], { duration: 1500 });
  };

  // После открытия ленты с конца. Событие прокрутки придёт позже, а до него лента
  // считала бы, что человек внизу, и вернула бы его туда.
  useLayoutEffect(() => {
    if (!jumpTo) return;
    jump(jumpTo.messageId);
    onScroll();
  }, [jumpTo]);

  // От одного сообщения бывает несколько нитей: известна сама нить — ищем её.
  const pathOf = (originId: number, threadId?: number) =>
    threadId !== undefined ? pathToThread(threads, threadId) : findThreadPath(threads, originId);

  const openThread = (originId: number, threadId?: number) => {
    const path = pathOf(originId, threadId);
    if (path) props.onOpenThread(path);
    else jump(originId);
  };

  const sourceThread = (originId: number, threadId?: number): string | undefined => {
    const path = pathOf(originId, threadId);
    const thread = path && threadAt(threads, path);
    return thread ? threadTitle(thread, t('chat.threadFallback')) : undefined;
  };

  const dayLabel = (iso: string) => {
    const ago = daysAgo(iso);
    if (ago === 0) return t('chat.today');
    if (ago === 1) return t('chat.yesterday');
    return formatDay(iso);
  };

  const groups = buildFeed(messages);

  return (
    <div className="relative min-h-0 flex-1">
      <div
        ref={scroller}
        onScroll={onScroll}
        data-testid="feed"
        className="h-full overflow-y-auto px-4 pb-4 pt-5"
      >
        <div ref={content} role="log" className="mx-auto max-w-[720px]">
          {intro}
          {messages.length === 0 && (
            <p className="py-16 text-center text-sm text-muted-foreground">{t('chat.noMessages')}</p>
          )}
          {groups.map((group, g) => {
            const user = userOf(group.authorId);
            const header = (
              <div className="flex items-baseline gap-2 text-sm">
                <UserName name={user.name} kind={user.kind} className="font-semibold" />
                <time
                  className="text-xs text-muted-foreground"
                  dateTime={group.createdAt}
                  title={formatDateTime(group.createdAt)}
                >
                  {formatClock(group.createdAt)}
                </time>
              </div>
            );
            return (
              <div key={group.key}>
                {group.startsDay && (
                  <div className="my-4 flex items-center gap-3 text-xs text-muted-foreground first:mt-0">
                    <span className="h-px flex-1 bg-border" />
                    {dayLabel(group.createdAt)}
                    <span className="h-px flex-1 bg-border" />
                  </div>
                )}
                <div className="mb-3 grid grid-cols-[2rem_minmax(0,1fr)] gap-x-3">
                  <Avatar id={user.id} name={user.name} kind={user.kind} className="mt-0.5" />
                  <div className="min-w-0">
                    {group.items.map((item, i) => {
                      if (item.type === 'steps') {
                        const isLast = g === groups.length - 1 && i === group.items.length - 1;
                        const stepIds = new Set(item.steps.map((s) => s.id));
                        return (
                          <div key={item.key}>
                            {i === 0 && header}
                            <StepsBlock
                              steps={item.steps}
                              author={user.name}
                              live={isLast && workers.some((w) => w.id === group.authorId)}
                            />
                            {/* Нити от шагов (их начинали, пока шаги были репликами). */}
                            {threads
                              .filter((th) => stepIds.has(th.start_message_id ?? 0))
                              .map((th) => (
                                <button
                                  key={th.id}
                                  data-testid="thread-link"
                                  className="link mr-3 text-[13px]"
                                  onClick={() => props.onOpenThread([th.id])}
                                >
                                  {threadTitle(th, t('chat.threadFallback'))}
                                </button>
                              ))}
                          </div>
                        );
                      }
                      const { message } = item;
                      const index = messages.indexOf(message);
                      const parent = message.parent_id
                        ? messages.find((m) => m.id === message.parent_id)
                        : undefined;
                      // Ответ сразу под вопросом понятен и без цитаты.
                      const quoted = parent && messages[index - 1] !== parent ? parent : undefined;
                      return (
                        <MessageItem
                          key={item.key}
                          chatId={feedId}
                          message={message}
                          author={user.name}
                          header={i === 0 ? header : undefined}
                          parent={
                            quoted && { author: userOf(quoted.author_id).name, message: quoted }
                          }
                          names={writtenByPerson(message) ? namesOfPerson : names}
                          threads={threads.filter((th) => th.start_message_id === message.id)}
                          sourceThread={
                            message.thread_of_id
                              ? sourceThread(message.thread_of_id, message.report_thread_id)
                              : undefined
                          }
                          actions={actions}
                          onOpenThread={openThread}
                          onJump={jump}
                        />
                      );
                    })}
                  </div>
                </div>
              </div>
            );
          })}
          {workers.length > 0 && (
            <div
              data-testid="working"
              className="flex items-center gap-2 pl-11 text-[13px] text-muted-foreground"
            >
              <WorkingDot />
              {t('chat.working', { names: workerNames, count: workers.length })}
            </div>
          )}
        </div>
      </div>
      {hasNew && (
        <Button
          size="sm"
          className="absolute bottom-3 left-1/2 -translate-x-1/2 rounded-full"
          onClick={toBottom}
        >
          {t('chat.newMessages')}
        </Button>
      )}
    </div>
  );
});
