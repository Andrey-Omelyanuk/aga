import { useCallback, useState } from 'react';
import type { ChatMessage } from '@/models/chat';

/** Что вписать в поле ответа. Объект новый на каждое нажатие: одно и то же место
 *  ролика можно отметить дважды. */
export interface ReplyNote {
  text: string;
}

/** Сообщение, на которое человек отвечает в этой ленте. */
export function useReply() {
  const [reply, setReply] = useState<{ message: ChatMessage; note?: ReplyNote } | null>(null);
  const startReply = useCallback((message: ChatMessage, note?: string) => {
    setReply({ message, note: note === undefined ? undefined : { text: note } });
  }, []);
  const cancelReply = useCallback(() => setReply(null), []);
  return { reply, startReply, cancelReply };
}
