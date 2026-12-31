import { observer } from 'mobx-react-lite';
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { AudioLines, Mic } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { UserName } from '@/components/core/UserName';
import { cn } from '@/lib/utils';
import {
  COMMON_ADDRESSES,
  filesCaption,
  messageApi,
  plainPreview,
  type ChatMessage,
  type ChatParticipant,
} from '@/models/chat';
import { coreFilesApi } from '@/models/files';
import { formatPlayTime } from '@/utils/dates';
import { toaster } from '@/utils/toaster';
import { useAction } from '@/utils/useAction';
import { talk, voicePlayer } from './talk';
import type { ReplyNote } from './useReply';
import { useHold } from './useHold';
import { useVoice } from './useVoice';

/** Предел высоты поля: дальше текст прокручивается внутри. */
const MAX_HEIGHT_PX = 200;

/** Неотправленный текст по чатам: переход в другой чат его не теряет и не
 *  переносит. Живёт до перезагрузки страницы. */
const drafts = new Map<number, string>();

/** На сенсорном экране фокус в поле поднимает клавиатуру поверх чата. */
const isTouch = () => window.matchMedia?.('(hover: none)').matches ?? false;

// Пункт подсказки: имя для дополнения и необязательная подсказка (у сокращений
// — их текст, у общих обращений — к кому они, у участников её нет).
interface MentionItem {
  id: number | string;
  name: string;
  hint?: string;
  /** Вид пользователя у `@`-подсказки: у бота — значок. */
  kind?: string;
}

/** Файл к следующему сообщению. `voice` — запись голоса: `heard` — её текст уже в
 *  поле, `unheard` — ещё не расшифрована; у обычного файла его нет. */
interface Pending {
  file: File;
  voice?: 'heard' | 'unheard';
}

export interface ComposerProps {
  chatId: number;
  placeholder: string;
  participants: ChatParticipant[];
  /** Кого ещё можно позвать в чат через `@имя`. */
  invitable: ChatParticipant[];
  shortcuts: Array<{ id: number; name: string; content: string }>;
  /** Сообщение, на которое пойдёт ответ, и что вписать в поле. */
  replyTo?: { author: string; message: ChatMessage; note?: ReplyNote } | null;
  onCancelReply?: () => void;
  /** Отправлено: перечитать чат. */
  onSent: () => void;
  /** Имя дежурного: он ответит, если никого не позвать. С ним есть и режим
   *  «Общение»: ответ дежурного звучит. */
  duty?: string | null;
  /** Подсказка о клавишах под полем (в узкой нити её нет). */
  hint?: boolean;
  /** Чат проекта кластера: команд у него нет, `@team` зовёт админов. */
  isPrivate?: boolean;
}

/** Поле ввода чата или нити: растёт с текстом, подсказывает `@имя` и
 *  `/сокращение`, прикрепляет файлы (кнопкой, вставкой, перетаскиванием),
 *  записывает голос, пока держат кнопку или Ctrl+Пробел (запись — файлом,
 *  расшифровка — в текст, и сообщение сразу уходит), и отвечает на выбранное
 *  сообщение (`parent_id`) — так же отвечают на вопрос агента. Здесь же включают
 *  «Общение» (`talk.ts`).
 *  Монтировать с `key={chatId}`. */
export const Composer = observer((props: ComposerProps) => {
  const { chatId, placeholder, participants, invitable, shortcuts, replyTo, onCancelReply, onSent } = props;
  const { isPrivate } = props;
  const talking = !!props.duty && talk.isOn(chatId);
  const { t } = useTranslation();
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const attachInput = useRef<HTMLInputElement>(null);
  const [draft, setDraftState] = useState(() => drafts.get(chatId) ?? '');
  const [dragging, setDragging] = useState(false);
  // Файлы к следующему сообщению: загружаются при отправке, до него самого.
  // Голос уходит сам, спустя секунды и даже после перехода в другой чат, поэтому
  // файлы и ответ он берёт из `ref`: в замыкании они были бы с начала записи.
  const [files, setFilesState] = useState<Pending[]>([]);
  const pending = useRef<Pending[]>([]);
  const setFiles = (next: Pending[]) => {
    pending.current = next;
    setFilesState(next);
  };
  // Что загрузилось до отказа: повторная отправка это не загружает.
  const uploaded = useRef(new Map<File, number>());
  const [sending, setSending] = useState(false);

  const setDraft = (text: string) => {
    setDraftState(text);
    if (text) drafts.set(chatId, text);
    else drafts.delete(chatId);
  };

  const replyId = replyTo?.message.id;
  const parentId = useRef(replyId);
  useEffect(() => {
    parentId.current = replyId;
    // При ответе человек сам шёл печатать — клавиатура нужна.
    if (replyId === undefined && isTouch()) return;
    inputRef.current?.focus();
  }, [replyId]);

  const note = replyTo?.note;
  useEffect(() => {
    if (!note) return;
    // Написанное не пропадает: следующее замечание — с новой строки.
    const before = (drafts.get(chatId) ?? '').trimEnd();
    const text = before ? `${before}\n${note.text}` : note.text;
    drafts.set(chatId, text);
    setDraftState(text);
    const el = inputRef.current;
    el?.focus();
    requestAnimationFrame(() => el?.setSelectionRange(text.length, text.length));
  }, [note, chatId]);

  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT_PX)}px`;
  }, [draft]);

  const addFiles = (list: FileList | null) => {
    // Копия сразу: браузер опустошает список вместе с полем или концом события.
    const added = [...(list ?? [])].map((file) => ({ file }));
    // Пока сообщение уходит, его файлы не меняются.
    if (added.length > 0 && !sending) setFiles([...pending.current, ...added]);
  };

  // Поле очищается только после успешной отправки: при ошибке текст и файлы
  // остаются. Повторный клик во время отправки дубль не создаёт.
  const { act } = useAction(() => {
    setDraft('');
    setFiles([]);
    // Голос отправился после ухода из чата: на странице уже другой, и прежний
    // показался бы вместо него.
    if (!inputRef.current) return;
    onCancelReply?.();
    onSent();
  });
  const { act: actOnFiles } = useAction();
  const uploadOnce = async (file: File): Promise<number> => {
    const id = uploaded.current.get(file) ?? (await coreFilesApi.upload(chatId, file.name, file));
    uploaded.current.set(file, id);
    return id;
  };

  // Файлы и текст — те, что в поле сейчас.
  const deliver = async () => {
    const text = (drafts.get(chatId) ?? '').trim();
    const attached = pending.current;
    const body = text || (attached.length > 0 ? filesCaption(attached.map(({ file }) => file)) : '');
    if (!body) return;
    setSending(true);
    const upload = async () => {
      for (const { file } of attached) await uploadOnce(file);
    };
    // Файл не загрузился — не уходит и сообщение: агент начал бы работу без него.
    if (await actOnFiles(upload, null, 'files.attachError')) {
      const idsOf = (list: Pending[]) => list.map(({ file }) => uploaded.current.get(file)!);
      const ids = idsOf(attached);
      // Текст стёрли — запись снова единственное, что агент получит.
      const voices = text ? idsOf(attached.filter((f) => f.voice === 'heard')) : [];
      // Отправка могла удаться и при потерянном ответе — тогда эти id уже заняты.
      uploaded.current.clear();
      // Режим — какой сейчас: пока голос расшифровывался, его могли переключить.
      const fromTalk = !!props.duty && talk.isOn(chatId);
      const send = () => messageApi.send(chatId, body, parentId.current, ids, voices, fromTalk);
      await act(send, null, 'chat.sendFailed');
    }
    setSending(false);
  };

  // Голос загружается сразу: запись уже в ядре, даже если расшифровка не удалась.
  const { act: actOnVoice, busy: transcribing } = useAction();
  const transcribe = async (voice: File) => {
    const before = drafts.get(chatId) ?? '';
    let typing = false;
    const hear = async () => {
      const upload = await uploadOnce(voice);
      const intoEmpty = !(drafts.get(chatId) ?? '').trim();
      const text = await coreFilesApi.transcribe(chatId, upload, intoEmpty);
      const now = drafts.get(chatId) ?? '';
      typing = now !== before;
      setDraft(now.trim() ? `${now.trimEnd()} ${text}` : text);
      setFiles(pending.current.map((f) => (f.file === voice ? { ...f, voice: 'heard' } : f)));
      if (!isTouch()) inputRef.current?.focus();
    };
    if (!(await actOnVoice(hear, null, 'chat.transcribeFailed'))) return;
    // Человек ещё пишет или рядом запись без текста: сообщение ушло бы неполным.
    if (typing || pending.current.some((f) => f.voice === 'unheard')) return;
    await deliver();
  };
  const { act: actOnMic, busy: askingMic } = useAction();
  const voice = useVoice(
    (recorded) => {
      setFiles([...pending.current, { file: recorded, voice: 'unheard' }]);
      void transcribe(recorded);
    },
    () => toaster.show({ message: t('chat.holdToRecord') }),
  );
  // Бот молчит, пока говорит человек, — с нажатия, а не с первого звука.
  const speaking = askingMic || voice.recording;
  useEffect(() => {
    if (!speaking) return;
    voicePlayer.pause();
    return () => voicePlayer.resume();
  }, [speaking]);
  // Сообщение без записи или её текста ушло бы агенту неполным.
  const busy = sending || transcribing || voice.recording;
  const micHold = useHold(
    inputRef,
    () => {
      if (!busy && !askingMic) void actOnMic(voice.start, null, 'chat.micUnavailable');
    },
    voice.stop,
  );

  const send = () => {
    if (!busy) void deliver();
  };

  // Автодополнение при вводе: «/» — сокращения (перечень с Config → Shortcuts),
  // «@» — люди: сначала участники открытого чата, затем остальные пользователи
  // (упоминание `@имя` зовёт того, кого спрашивают, — в том числе агента,
  // который обслуживает пользователя), последними — `@team` и `@here`: Enter сразу
  // после «@» не должен звать всю команду. Список фильтруется по мере набора,
  // Tab/Enter дополняет до «/имя » / «@имя » (пробел вставляется сам). Escape
  // прячет список, не трогая текст.
  const currentWord = draft.split(/\s/).at(-1)!;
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
        .filter((p) => p.name.toLowerCase().startsWith(q))
        .sort((a, b) => a.name.localeCompare(b.name));
    const common = COMMON_ADDRESSES.filter((name) => name.startsWith(q)).map((name) => ({
      id: name,
      name,
      hint: t(name === 'team' ? (isPrivate ? 'chat.toAdmins' : 'chat.toTeam') : 'chat.toHere'),
    }));
    return [
      ...[...people(participants), ...people(invitable)].map(({ id, name, kind }) => ({ id, name, kind })),
      ...common,
    ];
  }, [queryPart, trigger, shortcuts, participants, invitable, isPrivate, t]);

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
    const value = `${draft.slice(0, draft.length - currentWord.length)}${trigger}${item.name} `;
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
      send();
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
        setDragging(false);
        if (!e.dataTransfer.files.length) return;
        e.preventDefault();
        addFiles(e.dataTransfer.files);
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
          // Большой файл грузится долго: дописанное за это время пропало бы.
          readOnly={sending && files.length > 0}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onPaste={(e) => {
            if (!e.clipboardData.files.length) return;
            e.preventDefault();
            addFiles(e.clipboardData.files);
          }}
        />
        {files.length > 0 && (
          <div
            data-testid="pending-attachment"
            className="mt-1.5 flex max-w-full flex-wrap items-center gap-1.5 text-xs text-muted-foreground"
          >
            {files.map(({ file, voice: kind }, i) => (
              <span
                key={`${i}-${file.name}`}
                className="flex max-w-full items-center rounded-md border border-border pl-2 text-foreground"
              >
                <span className="truncate">{file.name}</span>
                {kind === 'unheard' && !transcribing && (
                  <button
                    type="button"
                    className="link shrink-0 pl-2"
                    disabled={busy}
                    onClick={() => void transcribe(file)}
                  >
                    {t('chat.transcribe')}
                  </button>
                )}
                <button
                  aria-label={`${t('files.detach')}: ${file.name}`}
                  className="px-2 py-0.5 text-muted-foreground hover:text-foreground disabled:opacity-50"
                  disabled={sending || transcribing}
                  onClick={() => setFiles(pending.current.filter((f) => f.file !== file))}
                >
                  ✕
                </button>
              </span>
            ))}
            {sending && <span>{t('files.loading')}</span>}
            {transcribing && <span>{t('chat.transcribing')}</span>}
          </div>
        )}
        {/* Кто возьмёт ответ на сообщение, зависит от его автора. */}
        {props.duty && !replyTo && (
          <p data-testid="duty" className="mt-1 truncate text-xs text-muted-foreground">
            {t('chat.dutyAnswers')} <UserName name={props.duty} kind="bot" />
          </p>
        )}
        <div className="mt-1.5 flex items-center gap-3">
          <input
            ref={attachInput}
            type="file"
            multiple
            className="hidden"
            aria-label={t('files.attach')}
            onChange={(e) => {
              addFiles(e.target.files);
              // Иначе убранный файл не выбрать снова: поле не изменится.
              e.target.value = '';
            }}
          />
          <Button
            variant="ghost"
            size="sm"
            className="-ml-1.5 px-1.5 text-muted-foreground"
            onClick={() => attachInput.current?.click()}
          >
            {t('files.attach')}
          </Button>
          {/* `touch-none` и без меню: долгое касание иначе прервёт браузер. */}
          <Button
            variant="ghost"
            size="sm"
            className={cn(
              'touch-none select-none gap-1.5 px-1.5 tabular-nums',
              voice.recording ? 'text-destructive hover:text-destructive' : 'text-muted-foreground',
            )}
            aria-label={t(voice.recording ? 'chat.recordingVoice' : 'chat.recordVoice')}
            aria-keyshortcuts="Control+Space"
            title={t('chat.holdToRecord')}
            disabled={sending || transcribing}
            onContextMenu={(e) => e.preventDefault()}
            {...micHold}
          >
            <Mic className={cn(voice.recording && 'animate-pulse')} />
            {voice.recording && formatPlayTime(voice.seconds)}
          </Button>
          {props.duty && (
            <Button
              variant="ghost"
              size="sm"
              className={cn('gap-1.5 px-1.5', talking ? 'bg-primary-soft text-primary' : 'text-muted-foreground')}
              aria-label={t('chat.talk')}
              aria-pressed={talking}
              title={t(talking ? 'chat.talkOff' : 'chat.talkOn')}
              onClick={() => talk.set(chatId, !talking)}
            >
              <AudioLines />
              <span className="hidden sm:inline">{t('chat.talk')}</span>
            </Button>
          )}
          <span className="flex-1 truncate text-xs text-muted-foreground">
            {props.hint && <span className="hidden sm:inline">{t('chat.inputHint')}</span>}
          </span>
          <Button
            size="sm"
            onClick={send}
            disabled={busy || (!draft.trim() && files.length === 0)}
          >
            {t('chat.send')}
          </Button>
        </div>
      </div>
    </div>
  );
});
