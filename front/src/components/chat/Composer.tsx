import { observer } from 'mobx-react-lite';
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { UserName } from '@/components/core/UserName';
import { cn } from '@/lib/utils';
import { messageApi, plainPreview, type ChatMessage, type ChatParticipant } from '@/models/chat';
import { coreFilesApi } from '@/models/files';
import { toaster } from '@/utils/toaster';
import type { FeedUser } from './MessageFeed';

/** Предел высоты поля: дальше текст прокручивается внутри. */
const MAX_HEIGHT_PX = 200;

/** Неотправленный текст по чатам: переход в другой чат его не теряет и не
 *  переносит. Живёт до перезагрузки страницы. */
const drafts = new Map<number, string>();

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

export interface ComposerProps {
  chatId: number;
  placeholder: string;
  participants: ChatParticipant[];
  users: FeedUser[];
  shortcuts: Array<{ id: number; name: string; content: string }>;
  /** Сообщение, на которое пойдёт ответ. */
  replyTo?: { author: string; message: ChatMessage } | null;
  onCancelReply?: () => void;
  /** Отправлено: перечитать чат. */
  onSent: () => void;
  /** Подсказка о клавишах под полем (в узкой нити её нет). */
  hint?: boolean;
}

/** Поле ввода чата или нити: растёт с текстом, подсказывает `@имя` и
 *  `/сокращение`, прикрепляет файл (кнопкой, вставкой, перетаскиванием) и
 *  отвечает на выбранное сообщение (`parent_id`) — так же отвечают на вопрос
 *  агента. Монтировать с `key={chatId}`. */
export const Composer = observer((props: ComposerProps) => {
  const { chatId, placeholder, participants, users, shortcuts, replyTo, onCancelReply, onSent } = props;
  const { t } = useTranslation();
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const attachInput = useRef<HTMLInputElement>(null);
  const [draft, setDraftState] = useState(() => drafts.get(chatId) ?? '');
  const [sending, setSending] = useState(false);
  const [dragging, setDragging] = useState(false);
  // Файл к следующему сообщению: прикрепляется после отправки (автор —
  // тот же человек, файл ложится в файлы чата).
  const [attachment, setAttachment] = useState<File | null>(null);

  const setDraft = (text: string) => {
    setDraftState(text);
    if (text) drafts.set(chatId, text);
    else drafts.delete(chatId);
  };

  const replyId = replyTo?.message.id;
  useEffect(() => {
    // На сенсорном экране фокус поднял бы клавиатуру поверх чата; при ответе
    // человек сам шёл печатать.
    if (replyId === undefined && window.matchMedia?.('(hover: none)').matches) return;
    inputRef.current?.focus();
  }, [replyId]);

  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [draft]);

  const clearAttachment = () => {
    setAttachment(null);
    if (attachInput.current) attachInput.current.value = '';
  };

  // Черновик очищается только после успешной отправки: при ошибке текст
  // остаётся в поле. Повторный клик во время отправки дубль не создаёт.
  const send = async () => {
    const body = draft.trim() || (attachment ? `📎 ${attachment.name}` : '');
    if (!body || sending) return;
    setSending(true);
    try {
      const sent = await messageApi.send(chatId, body, replyId);
      if (attachment) {
        try {
          await coreFilesApi.attach(sent.data.message.id, attachment.name, attachment);
        } catch {
          toaster.show({ message: t('files.attachError'), intent: 'danger' });
        }
        clearAttachment();
      }
      setDraft('');
      onCancelReply?.();
      onSent();
    } catch {
      toaster.show({ message: t('chat.sendFailed'), intent: 'danger' });
    } finally {
      setSending(false);
    }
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
      return shortcuts
        .filter((s) => s.name.toLowerCase().startsWith(q))
        .sort((a, b) => a.name.localeCompare(b.name))
        .map((s) => ({ id: s.id, name: s.name, hint: s.content }));
    }
    const people = (list: Array<{ id: number; name: string; kind?: string }>) =>
      list
        .filter((p) => p.kind !== 'agent')
        .filter((p) => p.name.toLowerCase().startsWith(q))
        .sort((a, b) => a.name.localeCompare(b.name));
    const inChat = people(participants);
    const others = people(users).filter((u) => !inChat.some((p) => p.id === u.id));
    return [...inChat, ...others].map((p) => ({ id: p.id, name: p.name, kind: p.kind }));
  }, [queryPart, trigger, shortcuts, users, participants]);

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

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // Enter во время набора через IME выбирает вариант, а не отправляет.
    if (e.nativeEvent.isComposing) return;
    if (listOpen) {
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey)) {
        e.preventDefault();
        if (selected) complete(selected);
        return;
      }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const step = e.key === 'ArrowDown' ? 1 : -1;
        setHighlight((h) => (h + step + matches.length) % matches.length);
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        setDismissed(true);
        return;
      }
    }
    if (e.key === 'Escape' && replyTo) {
      e.preventDefault();
      onCancelReply?.();
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void send();
    }
  };

  return (
    <div
      data-testid="composer"
      className="relative mx-auto w-full max-w-[720px]"
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes('Files')) return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={(e) => {
        const file = e.dataTransfer.files[0];
        setDragging(false);
        if (!file) return;
        e.preventDefault();
        setAttachment(file);
      }}
    >
      {listOpen ? (
        <ul
          role="listbox"
          className="absolute bottom-full left-0 z-20 mb-1 max-h-48 w-full overflow-y-auto rounded-lg border border-border bg-popover py-1 shadow-lg"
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
      <div
        className={cn(
          'rounded-xl border border-input bg-background px-3 pb-2 pt-2.5 transition-colors focus-within:border-ring',
          dragging && 'border-dashed border-ring bg-primary-soft',
        )}
      >
        {replyTo && (
          <div
            data-testid="reply-to"
            className="mb-2 flex items-center gap-2 border-l-2 border-primary pl-2 text-xs text-muted-foreground"
          >
            <span className="min-w-0 flex-1 truncate">
              {t('chat.replyTo')} {replyTo.author}: {plainPreview(replyTo.message.body)}
            </span>
            <button aria-label={t('chat.cancelReply')} className="px-1 hover:text-foreground" onClick={onCancelReply}>
              ✕
            </button>
          </div>
        )}
        <textarea
          ref={inputRef}
          className="block w-full resize-none bg-transparent text-base leading-relaxed outline-none placeholder:text-muted-foreground md:text-sm md:leading-relaxed"
          placeholder={placeholder}
          aria-label={placeholder}
          rows={1}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onPaste={(e) => {
            const file = e.clipboardData.files[0];
            if (!file) return;
            e.preventDefault();
            setAttachment(file);
          }}
        />
        {attachment && (
          <div
            data-testid="pending-attachment"
            className="mt-1.5 flex max-w-full items-center gap-2 text-xs text-muted-foreground"
          >
            <span className="truncate rounded-md border border-border px-2 py-0.5 text-foreground">
              {attachment.name}
            </span>
            <button aria-label={t('files.detach')} className="px-1 hover:text-foreground" onClick={clearAttachment}>
              ✕
            </button>
          </div>
        )}
        <div className="mt-1.5 flex items-center gap-3">
          <input
            ref={attachInput}
            type="file"
            className="hidden"
            aria-label={t('files.attach')}
            onChange={(e) => setAttachment(e.target.files?.[0] ?? null)}
          />
          <Button
            variant="ghost"
            size="sm"
            className="-ml-1.5 px-1.5 text-muted-foreground"
            onClick={() => attachInput.current?.click()}
          >
            {t('files.attach')}
          </Button>
          <span className="flex-1 truncate text-xs text-muted-foreground">
            {props.hint && <span className="hidden sm:inline">{t('chat.inputHint')}</span>}
          </span>
          <Button size="sm" onClick={() => void send()} disabled={sending || (!draft.trim() && !attachment)}>
            {t('chat.send')}
          </Button>
        </div>
      </div>
    </div>
  );
});
