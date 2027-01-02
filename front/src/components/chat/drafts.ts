import me from '@/services/me';

/** Неотправленный текст по чатам: переход в другой чат и перезагрузка страницы его не
 *  теряют. Помнит браузер, по человеку: общий на все устройства черновик затирали бы с
 *  каждого из них. */
const key = (chatId: number) => `aga_draft_${me.user?.id ?? 0}_${chatId}`;

/** Черновики этой вкладки. Хранилище у вкладок общее, и без своей копии чат, открытый
 *  в двух, отправил бы текст, набранный в соседней. */
const texts = new Map<string, string>();

export const drafts = {
  get(chatId: number): string {
    const name = key(chatId);
    let text = texts.get(name);
    if (text === undefined) texts.set(name, (text = localStorage.getItem(name) ?? ''));
    return text;
  },

  set(chatId: number, text: string): void {
    const name = key(chatId);
    texts.set(name, text);
    try {
      if (text) localStorage.setItem(name, text);
      else localStorage.removeItem(name);
    } catch {
      // Хранилище переполнено: черновик доживёт до перезагрузки.
    }
  },
};
