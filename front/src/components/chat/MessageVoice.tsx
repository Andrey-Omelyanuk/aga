import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { Square, Volume2 } from 'lucide-react';
import { voicePlayer, type VoiceFailure } from './talk';

export const VoiceFailureText = ({ failure }: { failure: VoiceFailure }) => {
  const { t } = useTranslation();
  return (
    <span role="alert" className="text-destructive">
      {failure.blocked
        ? t('chat.soundBlocked')
        : [t('chat.voiceFailed'), failure.reason].filter(Boolean).join(': ')}
    </span>
  );
};

/** Запись ответа из режима «Общение»: включить, остановить, почему не звучит. Её
 *  видит только тот, кто спросил. */
export const MessageVoice = observer(({ messageId }: { messageId: number }) => {
  const { t } = useTranslation();
  const isCurrent = voicePlayer.current === messageId;
  const failure = voicePlayer.failures.get(messageId);
  const Icon = isCurrent ? Square : Volume2;
  return (
    <div data-testid="message-voice" className="mt-0.5 flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
      <button
        type="button"
        className="inline-flex items-center gap-1 hover:text-foreground"
        onClick={() => (isCurrent ? voicePlayer.stop() : voicePlayer.play(messageId))}
      >
        <Icon aria-hidden className="h-3.5 w-3.5" />
        {t(isCurrent ? 'chat.stopVoice' : 'chat.playVoice')}
      </button>
      {isCurrent && !voicePlayer.playing && <span>{t('chat.voicing')}</span>}
      {failure && <VoiceFailureText failure={failure} />}
    </div>
  );
});
