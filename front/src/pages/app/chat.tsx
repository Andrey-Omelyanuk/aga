import { observer } from 'mobx-react-lite';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { ChatList } from '@/components/chat/ChatList';
import { MessageList } from '@/components/chat/MessageList';
import { UserName } from '@/components/core/UserName';
import { Chat, collectThreadIds, loadChatDetail, messageApi } from '@/models/chat';
import { coreFilesApi } from '@/models/files';
import { Agent, Shortcut } from '@/models/project';
import { User } from '@/models/core';
import { useQuery } from '@/utils/mobx';
import pub_sub from '@/services/pub-sub';
import { cn } from '@/lib/utils';
import { toaster } from '@/utils/toaster';
import { throttle } from '@/utils/throttle';

// Начало последнего слова в тексте: всё после последнего пробельного символа
// (пробела или перевода строки). Сокращение подсказывается, когда текущее
// слово начинается с «/».
function lastWordStart(text: string): number {
  for (let i = text.length - 1; i >= 0; i--) {
    if (/\s/.test(text[i])) return i + 1;
  }
  return 0;
}

// Пункт подсказки: имя для дополнения и необязательная подсказка (у сокращений
// — их текст, у участников её нет).
interface MentionItem {
  id: number;
  name: string;
  hint?: string;
  /** Вид пользователя у `@`-подсказки: у бота — значок. */
  kind?: string;
}

const ChatPage = observer(() => {
  const { id } = useParams();
  const navigate = useNavigate();
  const { t } = useTranslation();
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const [draft, setDraft] = useState('');
  const [currentChat, setCurrentChat] = useState<Chat | null>(null);
  const currentChatRef = useRef<Chat | null>(null);
  currentChatRef.current = currentChat;
  const [sending, setSending] = useState(false);
  // Файл к следующему сообщению: прикрепляется после отправки (автор —
  // тот же человек, файл ложится в файлы чата).
  const [attachment, setAttachment] = useState<File | null>(null);
  const attachInput = useRef<HTMLInputElement>(null);

  const chatId = id !== undefined && /^\d+$/.test(id) ? Number(id) : null;
  // Открытый сейчас чат: ответы запросов, начатых в другом чате, не должны
  // подменить открытый (переключение чата во время загрузки/отправки).
  const chatIdRef = useRef<number | null>(chatId);
  chatIdRef.current = chatId;

  const [chats] = useQuery(Chat, { autoupdate: true });
  const [agentList] = useQuery(Agent, { autoupdate: true });
  const [shortcuts] = useQuery(Shortcut, { autoupdate: true });
  const [users] = useQuery(User, { autoupdate: true });
  // Агент отвечает за своего пользователя: спросить агента — упомянуть `@имя`.
  const agents: string[] = agentList.items.filter((a) => a.enabled).map((a) => `@${a.user_name}`);

  const loadDetail = useCallback(
    (id: number, onDone?: (c: Chat) => void) => {
      void loadChatDetail(id).then(onDone).catch(() => {});
    },
    [],
  );

  // Текущий чат: GET /chats/:id. Обновления — по websocket (centrifuge,
  // общий канал common): на событие нового сообщения перезагружаем деталь
  // открытого чата и список чатов. Опроса по таймеру больше нет.
  useEffect(() => {
    if (chatId === null) {
      setCurrentChat(null);
      return;
    }
    let cancelled = false;
    const load = () =>
      loadChatDetail(chatId)
        .then((c) => {
          if (!cancelled) setCurrentChat(c);
        })
        .catch(() => {});
    void load();
    // Всплеск событий (агент публикует шаги один за другим) — не по запросу на
    // событие: первое перезагружает сразу, остальные в окне — одним повтором.
    const reloadDetail = throttle(() => void load(), 500);
    const reloadList = throttle(() => void chats.load(), 1000);
    const unsubscribe = pub_sub.on_message((data: any) => {
      // Событие приходит и для самих нитей (их id — тоже чаты): перезагружаем
      // открытый чат, если сообщение появилось в нём или в одной из его нитей.
      const open = currentChatRef.current;
      const threadIds = collectThreadIds(open?.threads ?? []);
      if (data?.chat_id === chatId || threadIds.includes(data?.chat_id)) reloadDetail();
      reloadList();
    });
    return () => {
      cancelled = true;
      reloadDetail.cancel();
      reloadList.cancel();
      unsubscribe();
    };
  }, [chatId]);

  useEffect(() => {
    if (inputRef.current) inputRef.current.focus();
  }, [chatId]);

  // Черновик очищается только после успешной отправки: при ошибке текст
  // остаётся в поле (раньше пропадал). Повторный клик во время отправки — нет.
  const send = async () => {
    const body = draft.trim() || (attachment ? `📎 ${attachment.name}` : '');
    if (!body || chatId === null || !currentChat || sending) return;
    setSending(true);
    try {
      if (attachment) {
        const sent = (await messageApi.send(chatId, body)).data as { message: { id: number } };
        try {
          await coreFilesApi.attach(sent.message.id, attachment.name, attachment);
        } catch {
          toaster.show({ message: t('files.attachError'), intent: 'danger' });
        }
        setAttachment(null);
        if (attachInput.current) attachInput.current.value = '';
      } else {
        await currentChat.action('messages', { body });
      }
      if (chatIdRef.current === chatId) setDraft('');
      const c = await loadChatDetail(chatId);
      if (chatIdRef.current === chatId) setCurrentChat(c);
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setSending(false);
    }
  };

  const createNew = async () => {
    const chat = new Chat({ title: t('chat.newSession') });
    await chat.create();
    navigate(`/chat/${chat.id}`);
  };

  const reloadDetail = () => {
    if (chatId === null) return;
    const id = chatId;
    loadDetail(id, (c) => {
      if (chatIdRef.current === id) setCurrentChat(c);
    });
  };

  // Автодополнение при вводе: «/» — сокращения (перечень с Config → Shortcuts),
  // «@» — люди: сначала участники открытого чата, затем остальные пользователи
  // (упоминание `@имя` зовёт того, кого спрашивают, — в том числе агента,
  // который обслуживает пользователя; агентов-участников в список не берём). Список
  // фильтруется по мере набора, Tab/Enter дополняет до «/имя » / «@имя »
  // (пробел вставляется сам). Escape прячет список, не трогая текст.
  const wordStart = lastWordStart(draft);
  const currentWord = draft.slice(wordStart);
  const trigger = currentWord.startsWith('/') ? '/' : currentWord.startsWith('@') ? '@' : null;
  const queryPart = trigger !== null ? currentWord.slice(1) : null;

  const matches = useMemo<MentionItem[]>(() => {
    if (queryPart === null) return [];
    const q = queryPart.toLowerCase();
    if (trigger === '/') {
      return shortcuts.items
        .filter((s) => s.name.toLowerCase().startsWith(q))
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((s) => ({ id: s.id, name: s.name, hint: s.content }));
    }
    if (trigger === '@') {
      const people = (list: Array<{ id: number; name: string; kind?: string }>) =>
        list
          .filter((p) => p.kind !== 'agent')
          .filter((p) => p.name.toLowerCase().startsWith(q))
          .sort((a, b) => a.name.localeCompare(b.name));
      const participants = people(currentChat?.participants ?? []);
      const others = people(users.items).filter(
        (u) => !participants.some((p) => p.id === u.id),
      );
      return [...participants, ...others].map((p) => ({ id: p.id, name: p.name, kind: p.kind }));
    }
    return [];
  }, [queryPart, trigger, shortcuts.items, users.items, currentChat?.participants]);

  const [dismissed, setDismissed] = useState(false);
  const [highlight, setHighlight] = useState(0);
  useEffect(() => {
    // Новое слово — сброс: список снова открыт, выбор на первом пункте.
    setDismissed(false);
    setHighlight(0);
  }, [queryPart]);

  const listOpen = !dismissed && queryPart !== null && matches.length > 0;
  const selected = matches.length > 0 ? matches[Math.min(highlight, matches.length - 1)] : null;

  const complete = (item: MentionItem) => {
    const value = `${draft.slice(0, wordStart)}${trigger}${item.name} `;
    setDraft(value);
    const el = inputRef.current;
    if (el) {
      // Каретку — в конец вставленного «/имя »/«@имя », дальше печатается текст.
      requestAnimationFrame(() => el.setSelectionRange(value.length, value.length));
      el.focus();
    }
  };

  const onInputKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (listOpen && e.key === 'Tab') {
      e.preventDefault();
      if (selected) complete(selected);
      return;
    }
    if (listOpen && e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      if (selected) complete(selected);
      return;
    }
    if (listOpen && e.key === 'ArrowDown') {
      e.preventDefault();
      setHighlight((h) => (h + 1) % matches.length);
      return;
    }
    if (listOpen && e.key === 'ArrowUp') {
      e.preventDefault();
      setHighlight((h) => (h - 1 + matches.length) % matches.length);
      return;
    }
    if (listOpen && e.key === 'Escape') {
      e.preventDefault();
      setDismissed(true);
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void send();
    }
  };

  return (
    // Телефон: либо список сессий, либо открытый чат (назад — в шапке чата);
    // с md — две колонки.
    <div className="flex h-full">
      <div
        className={cn(
          'w-full flex-col border-border bg-background md:flex md:w-64 md:border-r lg:w-72',
          chatId !== null ? 'hidden' : 'flex',
        )}
      >
        <div className="border-b border-border p-3 sm:p-4">
          <Select className="w-full">
            <option value="">{t('chat.selectAgent')}</option>
            {agents.map((a) => (
              <option key={a} value={a}>
                {a}
              </option>
            ))}
          </Select>
        </div>
        <div className="p-2.5">
          <Button variant="outline" className="w-full" onClick={createNew}>
            {t('chat.newSession')}
          </Button>
        </div>
        <ChatList
          chats={chats.items}
          currentId={chatId}
          onSelect={(cid) => navigate(`/chat/${cid}`)}
        />
      </div>

      <div
        className={cn(
          'min-w-0 flex-1 flex-col bg-background md:flex',
          chatId !== null ? 'flex' : 'hidden',
        )}
      >
        <div className="flex items-center gap-2 border-b border-border px-3 py-2 sm:px-5 sm:py-3.5">
          <Button
            variant="ghost"
            size="sm"
            className="-ml-2 shrink-0 md:hidden"
            onClick={() => navigate('/chat')}
          >
            ← {t('common.back')}
          </Button>
          <div className="truncate font-semibold text-foreground">
            {currentChat ? currentChat.title || `${t('chat.sessionNumber')}${currentChat.id}` : t('chat.selectSession')}
          </div>
        </div>
        <div className="flex-1 overflow-y-auto p-3 sm:p-5">
          {!currentChat ? (
            <EmptyState>
              <div className="text-4xl">💬</div>
              <p>{t('chat.selectOrNewSession')}</p>
            </EmptyState>
          ) : (
            <MessageList chat={currentChat} onChanged={reloadDetail} users={users.items} />
          )}
        </div>
        <div className="border-t border-border p-2.5 sm:p-3.5">
          <div className="relative">
            {listOpen ? (
              <ul
                role="listbox"
                className="absolute bottom-full left-0 mb-1 max-h-48 w-full overflow-y-auto rounded-lg border border-border bg-background py-1 shadow-lg"
              >
                {matches.map((item, i) => (
                  <li
                    key={item.id}
                    role="option"
                    aria-selected={i === highlight}
                    className={cn(
                      'flex cursor-pointer gap-2 px-3 py-1.5 text-sm',
                      i === highlight && 'bg-muted',
                    )}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      complete(item);
                    }}
                    onMouseEnter={() => setHighlight(i)}
                  >
                    <span className="shrink-0 font-semibold text-foreground">
                      {trigger}
                      <UserName name={item.name} kind={item.kind} />
                    </span>
                    {item.hint ? (
                      <span className="truncate text-xs text-muted-foreground">{item.hint}</span>
                    ) : null}
                  </li>
                ))}
              </ul>
            ) : null}
            {attachment && (
              <div className="mb-1 text-xs text-muted-foreground" data-testid="pending-attachment">
                📎 {attachment.name}{' '}
                <button className="link" onClick={() => setAttachment(null)}>
                  ✕
                </button>
              </div>
            )}
            <div className="flex gap-2">
              <input
                ref={attachInput}
                type="file"
                className="hidden"
                aria-label={t('files.attach')}
                onChange={(e) => setAttachment(e.target.files?.[0] ?? null)}
              />
              <Button
                variant="ghost"
                title={t('files.attach')}
                aria-label={t('files.attach')}
                onClick={() => attachInput.current?.click()}
              >
                📎
              </Button>
              <textarea
                ref={inputRef}
                className="min-h-[44px] min-w-0 flex-1 resize-none rounded-lg border border-input bg-transparent px-3 py-2.5 text-base md:text-sm outline-none placeholder:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring"
                placeholder={t('chat.messagePlaceholder')}
                rows={1}
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                onKeyDown={onInputKeyDown}
              />
              <Button onClick={send} disabled={sending}>
                {t('chat.send')}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
});

export default ChatPage;