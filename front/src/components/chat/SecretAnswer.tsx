import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { SecretTextarea } from '@/components/ui/secret-textarea';
import { messageApi } from '@/models/chat';
import { useAction } from '@/utils/useAction';

export interface SecretAnswerProps {
  chatId: number;
  /** Сообщение, в котором суперадмин просит ключ или пароль. */
  questionId: number;
  onAnswered: () => void;
}

/** Защищённое поле под вопросом суперадмина: значение уходит в ядро, а в чате
 *  вместо него `***`. «Не вводить» — обычный ответ, и ничего не меняется. */
export const SecretAnswer = ({ chatId, questionId, onAnswered }: SecretAnswerProps) => {
  const { t } = useTranslation();
  const [value, setValue] = useState('');
  const { act, busy } = useAction(onAnswered);

  const save = () => act(() => messageApi.giveSecret(questionId, value), null, 'chat.secretError');
  const decline = () =>
    act(() => messageApi.send(chatId, t('chat.secretDeclined'), questionId), null, 'chat.secretError');

  return (
    <div data-testid="secret-answer" className="mt-2 space-y-2">
      <SecretTextarea
        rows={1}
        aria-label={t('chat.secretValue')}
        placeholder={t('chat.secretValue')}
        value={value}
        onChange={(e) => setValue(e.target.value)}
      />
      <p className="text-xs text-muted-foreground">{t('chat.secretHint')}</p>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={busy || !value.trim()} onClick={() => void save()}>
          {t('common.save')}
        </Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void decline()}>
          {t('chat.secretDecline')}
        </Button>
      </div>
    </div>
  );
};
