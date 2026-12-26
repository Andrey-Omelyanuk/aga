import { Centrifuge, UnauthorizedError } from 'centrifuge';
import { reaction, type IReactionDisposer } from 'mobx';
import type { ChatMessage } from '@/models/chat';
import http from './http';
import me from './me';
import { wsUrl } from './endpoints';

// Каналы обновлений чата: один общий для всех аутентифицированных (см. историю
// chat-websocket-centrifuge) и закрытые чаты — на него ядро подписывает только
// админов. Пока без пер-чатовых каналов.
const CHANNELS = ['common', 'common-private'];

/** Событие чата. `chat` — в чате изменилось что-то кроме сообщений.
 *  `connected` — связь установлена, в том числе заново: пока её не было,
 *  события пропали. */
export type PubSubEvent =
  | { type: 'connected' }
  | { type: 'chat'; action: string; chat_id: number }
  /** Слишком длинное сообщение и сообщение закрытого чата приходят как null. */
  | { type: 'message'; chat_id: number; message_id: number; message: ChatMessage | null };

type EventHandler = (event: PubSubEvent) => void;

/** Клиент Centrifuge для реального времени: общий канал `common`, у админов —
 *  ещё и закрытых чатов, токен на подключение ядро выдаёт на `/connection-jwt/`. Подключается только у
 *  вошедшего (или в локальном режиме без SSO) и отключается при выходе. */
class PubSub {
  centrifuge: Centrifuge | null = null;
  private handlers: EventHandler[] = [];
  private watch: IReactionDisposer | null = null;

  private connect(): void {
    if (this.centrifuge) return;
    this.centrifuge = new Centrifuge(wsUrl(), {
      getToken: async () => {
        try {
          const response = await http.get('/connection-jwt/');
          return response.data.token;
        } catch (e) {
          // 401 (нет входа) или 404 (Centrifugo не настроен в ядре) — повтор
          // не поможет: UnauthorizedError останавливает переподключения.
          const status = (e as { response?: { status?: number } }).response?.status;
          if (status === 401 || status === 404) throw new UnauthorizedError('');
          throw e;
        }
      },
    });
    this.centrifuge.on('error', (ctx: any) => console.error(ctx));
    // Подписка серверная: connection-JWT несёт `channels`, и
    // Centrifugo сам подписывает соединение — в том числе заново после
    // переподключения. Клиентская подписка на тот же канал отвергалась
    // («already subscribed», 105), и после рестарта Centrifugo события в чат
    // переставали приходить (пойман e2e: 50-resilience).
    this.centrifuge.on('publication', (ctx: any) => {
      if (CHANNELS.includes(ctx.channel)) this.emit(ctx.data);
    });
    this.centrifuge.on('connected', () => this.emit({ type: 'connected' }));
    this.centrifuge.connect();
  }

  private emit(event: PubSubEvent): void {
    for (const handler of this.handlers) {
      try {
        handler(event);
      } catch (e) {
        console.error('pub-sub handler failed', e);
      }
    }
  }

  private disconnect(): void {
    this.centrifuge?.disconnect();
    this.centrifuge = null;
  }

  /// Подписка на события чатов. Возвращает функцию отписки.
  on_event(handler: EventHandler): () => void {
    this.handlers.push(handler);
    return () => {
      this.handlers = this.handlers.filter((h) => h !== handler);
    };
  }

  /// Ждёт результата входа (`me.init`) и держит подключение, пока
  /// пользователь вошёл: на экране входа не подключается (иначе
  /// `/connection-jwt/` → 401 и бесконечные переподключения), при выходе
  /// отключается.
  async init(): Promise<void> {
    if (this.watch) return;
    this.watch = reaction(
      () => me.is_ready && (me.user !== null || me.anonymous),
      (signedIn) => (signedIn ? this.connect() : this.disconnect()),
      { fireImmediately: true },
    );
    await me.ready();
  }
}

const pub_sub = new PubSub();
export default pub_sub;
