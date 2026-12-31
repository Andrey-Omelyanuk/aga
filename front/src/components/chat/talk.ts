import { useEffect, useRef } from 'react';
import { createAtom, makeAutoObservable } from 'mobx';
import { messageApi, type Chat, type ChatMessage } from '@/models/chat';
import me from '@/services/me';
import { errorText } from '@/utils/useAction';

/** Режим «Общение»: включён ли у этого человека в чате. Помнит браузер, по
 *  человеку: за одним компьютером бывают разные. */
class TalkStore {
  private changed = createAtom('talk');

  private key = (chatId: number) => `aga_talk_${me.user?.id ?? 0}_${chatId}`;

  isOn(chatId: number): boolean {
    this.changed.reportObserved();
    return localStorage.getItem(this.key(chatId)) !== null;
  }

  set(chatId: number, on: boolean): void {
    if (on) localStorage.setItem(this.key(chatId), '1');
    else localStorage.removeItem(this.key(chatId));
    this.changed.reportChanged();
  }
}

export const talk = new TalkStore();

/** Слышит ли текущий пользователь запись этого ответа. */
export const isHeard = (message: ChatMessage) => !!me.user && !!message.heard_by?.includes(me.user.id);

/** Почему ответ не прозвучал: браузер не дал включить звук или его не озвучили
 *  (`reason` — от ядра, если назвало). */
export type VoiceFailure = { blocked: true } | { blocked: false; reason: string };

/** Проигрыватель ответов: один на страницу, звучит один ответ, остальные ждут. */
class VoicePlayer {
  /** Ответ, который звучит или готовится. */
  current: number | null = null;
  /** Уже звучит, а не готовится. */
  playing = false;
  failures = new Map<number, VoiceFailure>();
  private queue: number[] = [];
  /** Человек говорит: пришедшее ждёт. */
  private listening = false;
  /** Оборвать то, что звучит. */
  private cut = () => {};
  // Один на все ответы: Safari пускает звук без нажатия только у того, что уже
  // звучал по нажатию.
  private audio: HTMLAudioElement | null = null;

  constructor() {
    makeAutoObservable<this, 'queue' | 'listening' | 'cut' | 'audio'>(this, {
      queue: false,
      listening: false,
      cut: false,
      audio: false,
    });
  }

  /** Пришёл ответ: прозвучит после тех, что раньше. */
  add(messageId: number): void {
    this.queue.push(messageId);
    void this.next();
  }

  /** Слушать этот ответ сейчас. */
  play(messageId: number): void {
    this.stop();
    this.add(messageId);
  }

  /** Замолчать и забыть, что ждало очереди. */
  stop(): void {
    this.queue = [];
    this.current = null;
    this.cut();
  }

  /** Человек заговорил: бот молчит, пока `resume` не скажет, что запись кончилась. */
  pause(): void {
    this.stop();
    this.listening = true;
  }

  resume(): void {
    this.listening = false;
    void this.next();
  }

  private async next(): Promise<void> {
    if (this.listening || this.current !== null) return;
    const id = this.queue.shift();
    if (id === undefined) return;
    this.current = id;
    this.playing = false;
    this.failures.delete(id);
    const stopped = new Promise<'cut'>((resolve) => {
      this.cut = () => resolve('cut');
    });
    const sounded = this.sound(id, stopped).catch(voiceFailure);
    const result = await Promise.race([sounded, stopped]);
    // Остановили — дальше решает тот, кто остановил.
    if (result === 'cut') return;
    this.finish(id, result ?? undefined);
  }

  private finish(id: number, failure?: VoiceFailure): void {
    if (failure) this.failures.set(id, failure);
    this.current = null;
    void this.next();
  }

  private started(): void {
    this.playing = true;
  }

  /** Загрузить запись и доиграть её до конца — или до `stopped`. */
  private async sound(id: number, stopped: Promise<'cut'>): Promise<void> {
    const voice = await Promise.race([messageApi.voice(id), stopped]);
    if (voice === 'cut') return;
    const audio = (this.audio ??= new Audio());
    const url = URL.createObjectURL(voice);
    try {
      const ended = new Promise<void>((resolve, reject) => {
        audio.onended = () => resolve();
        audio.onerror = () => reject(new Error('broken voice'));
      });
      audio.src = url;
      const playing = audio.play().then(() => this.started());
      const rest = Promise.all([playing, ended]);
      if ((await Promise.race([rest, stopped])) === 'cut') audio.pause();
    } finally {
      URL.revokeObjectURL(url);
    }
  }
}

/** Причина, по которой запись не прозвучала. */
export async function voiceFailure(e: unknown): Promise<VoiceFailure> {
  if ((e as Error)?.name === 'NotAllowedError') return { blocked: true };
  // Запись просили байтами — отказ ядра приходит ими же.
  const data = (e as { response?: { data?: unknown } })?.response?.data;
  return { blocked: false, reason: data instanceof Blob ? (await data.text()).trim() : errorText(e) };
}

export const voicePlayer = new VoicePlayer();

/** Пока чат открыт и режим в нём включён, новые ответы звучат сами. Вызывать в
 *  `observer`. */
export function useTalk(chat: Chat | null): void {
  const chatId = chat?.id;
  const on = !!chat?.duty && !chat.read_only && talk.isOn(chat.id);
  // До какого сообщения чат уже показан: прежние ответы сами не звучат.
  const shown = useRef<{ chatId?: number; last: number }>({ last: 0 });
  const messages = chat?.messages;
  useEffect(() => {
    if (!messages) return;
    const before = shown.current;
    shown.current = { chatId, last: messages.at(-1)?.id ?? 0 };
    if (!on || before.chatId !== chatId) return;
    messages.filter((m) => m.id > before.last && isHeard(m)).forEach((m) => voicePlayer.add(m.id));
  }, [chatId, messages, on]);
  useEffect(() => {
    if (!on) return;
    return () => voicePlayer.stop();
  }, [chatId, on]);
}
