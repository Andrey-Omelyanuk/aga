import http, { API_BASE } from '@/services/http';

/** Область файлов ядра: проекта, чата (корневого) или личные пользователя. */
export type FileAreaKind = 'project' | 'chat' | 'user';

/** Файл или папка ядра. `address` — адрес с секретной частью (`/f/...`):
 *  кто знает адрес, тот читает (без входа). */
export interface CoreFile {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  content_type: string;
  address: string;
  message_id?: number;
}

export interface CoreFolder {
  path: string;
  /** Адрес папки (её содержимое видит тот, кто знает адрес). */
  address: string | null;
  entries: CoreFile[];
}

/** Абсолютная ссылка на адрес файла или папки (адрес — на хосте API). */
export const addressUrl = (address: string) => `${API_BASE}${address}`;

export const coreFilesApi = {
  /** Содержимое папки области (`path` пусто — корень). */
  list: async (area: FileAreaKind, owner: number, path = ''): Promise<CoreFolder> =>
    (await http.get(`/files/${area}/${owner}`, { params: { path } })).data,
  /** Загрузить файл по пути (то же имя — перезапись). */
  put: async (area: FileAreaKind, owner: number, path: string, file: Blob): Promise<CoreFile> =>
    (
      await http.put(`/files/${area}/${owner}`, file, {
        params: { path },
        headers: { 'Content-Type': 'application/octet-stream' },
      })
    ).data,
  /** Загрузить файл к сообщению, которое ещё не отправлено; его id уходит вместе
   *  с сообщением (`messageApi.send`). */
  upload: async (chatId: number, name: string, file: Blob): Promise<number> =>
    (
      await http.put(`/chats/${chatId}/files`, file, {
        params: { name },
        headers: { 'Content-Type': 'application/octet-stream' },
      })
    ).data.id,
  /** Расшифровать голос, загруженный `upload` и ещё не отправленный. Обращения и
   *  команды ядро уже набрало: `@имя`, `/сокращение`; `intoEmpty` (поле ввода
   *  пустое) — ещё и `#конец`: он работает только в начале сообщения. */
  transcribe: async (chatId: number, uploadId: number, intoEmpty: boolean): Promise<string> =>
    (
      await http.post(`/chats/${chatId}/files/${uploadId}/transcript`, null, {
        params: { into_empty: intoEmpty },
      })
    ).data.text,
};
