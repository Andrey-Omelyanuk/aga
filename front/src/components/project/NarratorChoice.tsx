import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Check, Square, Volume2 } from 'lucide-react';
import { VoiceFailureText } from '@/components/chat/MessageVoice';
import { voiceFailure, type VoiceFailure } from '@/components/chat/talk';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { cn } from '@/lib/utils';
import { llmApi, type Llm, type NarratorVoice, type NarratorVoices } from '@/models/project';
import { errorText, useAction } from '@/utils/useAction';
import { LlmChoice } from './LlmChoice';

/** Предел ядра: `PREVIEW_CHARS`. */
const MAX_TEXT = 500;

/** Проба голоса: звучит одна, новая обрывает прежнюю. Прочитанное помнит, пока
 *  открыта страница: голоса сравнивают по кругу, а платный сервис берёт за каждый раз. */
function usePreview() {
  const [sounding, setSounding] = useState<{ voice: string; ready: boolean } | null>(null);
  const [failure, setFailure] = useState<VoiceFailure | null>(null);
  const player = useRef<HTMLAudioElement | null>(null);
  const read = useRef(new Map<string, string>());
  // Номер пробы: пока сервис читал, могли включить другую.
  const turn = useRef(0);

  const stop = () => {
    turn.current += 1;
    player.current?.pause();
    setSounding(null);
    setFailure(null);
  };

  const play = async (source: number | null, voice: string, text: string) => {
    stop();
    const mine = turn.current;
    const isMine = () => turn.current === mine;
    setSounding({ voice, ready: false });
    try {
      const key = JSON.stringify([source, voice, text]);
      if (!read.current.has(key)) {
        read.current.set(key, URL.createObjectURL(await llmApi.previewVoice(source, voice, text)));
      }
      if (!isMine()) return;
      const audio = (player.current ??= new Audio());
      audio.onended = () => isMine() && setSounding(null);
      audio.src = read.current.get(key)!;
      await audio.play();
      if (isMine()) setSounding({ voice, ready: true });
    } catch (e) {
      const reason = await voiceFailure(e);
      if (!isMine()) return;
      setSounding(null);
      setFailure(reason);
    }
  };

  useEffect(() => {
    const sounds = read.current;
    return () => {
      turn.current += 1;
      player.current?.pause();
      sounds.forEach((url) => URL.revokeObjectURL(url));
      sounds.clear();
    };
  }, []);

  return { sounding, failure, play, stop };
}

/** Голоса по движкам, в том порядке, в каком их назвал сервис. */
function grouped(voices: NarratorVoice[]) {
  const groups = new Map<string | null, NarratorVoice[]>();
  voices.forEach((v) => groups.set(v.group, [...(groups.get(v.group) ?? []), v]));
  return [...groups];
}

const named = (id: string): NarratorVoice => ({ id, name: id, group: null, noncommercial: false });

interface NarratorChoiceProps {
  connections: Llm[];
  /** Голос выбран или сменился. */
  onChanged: () => void;
}

/** Чем озвучивать ответы: голос выбирают на слух — каждый читает текст пробы по
 *  нажатию. Подключение в списке только показывает свои голоса: выбор — это голос. */
export const NarratorChoice = ({ connections, onChanged }: NarratorChoiceProps) => {
  const { t } = useTranslation();
  const used = connections.find((c) => c.narrator_voice)?.id ?? null;
  // Пока админ не открыл другие, видны голоса того, что озвучивает сейчас.
  const [opened, setOpened] = useState<number | null>();
  const source = opened === undefined ? used : opened;
  const [offer, setOffer] = useState<NarratorVoices | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [text, setText] = useState(() => t('config.previewSample'));
  const [other, setOther] = useState('');
  const { sounding, failure, play, stop } = usePreview();

  useEffect(() => {
    let isCurrent = true;
    setOffer(null);
    setRefusal(null);
    llmApi.narratorVoices(source).then(
      (voices) => isCurrent && setOffer(voices),
      (e) => isCurrent && setRefusal(errorText(e)),
    );
    return () => {
      isCurrent = false;
    };
  }, [source]);

  const { act, busy } = useAction(onChanged);
  const choose = async (voice: string) => {
    const save = () => llmApi.setNarrator(source, voice);
    if (!(await act(save, 'config.narratorLlmUpdated', 'config.narratorLlmUpdateFailed'))) return;
    setOffer((shown) => shown && { ...shown, chosen: voice });
    setOther('');
  };

  // Выбранный по имени среди названных сервисом не значится.
  const chosen = offer?.chosen ?? null;
  const isListed = offer?.voices.some((v) => v.id === chosen);
  const voices = [...(offer?.voices ?? []), ...(chosen !== null && !isListed ? [named(chosen)] : [])];

  const voice = ({ id, name }: NarratorVoice) => {
    const isSounding = sounding?.voice === id;
    const Icon = isSounding ? Square : Volume2;
    const isChosen = id === chosen;
    return (
      <span
        key={id}
        data-testid="voice"
        className={cn('inline-flex items-center rounded-md border', isChosen && 'border-primary bg-accent')}
      >
        <Button
          type="button"
          size="sm"
          variant="ghost"
          aria-label={`${t(isSounding ? 'chat.stopVoice' : 'chat.playVoice')}: ${name}`}
          disabled={!text.trim()}
          onClick={() => (isSounding ? stop() : void play(source, id, text))}
        >
          <Icon aria-hidden className={cn(isSounding && !sounding.ready && 'animate-pulse')} />
          {name}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          className="border-l px-2 text-muted-foreground"
          aria-label={`${t('config.chooseVoice')}: ${name}`}
          aria-pressed={isChosen}
          disabled={busy || isChosen}
          onClick={() => void choose(id)}
        >
          {isChosen ? <Check aria-hidden /> : t('config.chooseVoice')}
        </Button>
      </span>
    );
  };

  return (
    <section aria-label={t('config.narratorVoices')} className="w-full space-y-3 rounded-md border p-3">
      <LlmChoice
        label={t('config.narratorLlm')}
        tooltip={t('config.narratorLlmTooltip')}
        none={t('config.narratorLocal')}
        connections={connections}
        chosen={connections.find((c) => c.id === source)}
        disabled={false}
        onChoose={(id) => {
          stop();
          setOther('');
          setOpened(id);
        }}
      />
      <label className="block space-y-1 text-sm text-muted-foreground">
        {t('config.previewText')}
        <Textarea maxLength={MAX_TEXT} value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      {refusal !== null && (
        <p role="alert" className="text-sm text-destructive">
          {[t('config.voicesFailed'), refusal].filter(Boolean).join(': ')}
        </p>
      )}
      {!offer && refusal === null && <p className="text-sm text-muted-foreground">{t('config.voicesLoading')}</p>}
      {grouped(voices).map(([group, of]) => (
        <div key={group} className="space-y-1">
          {group && (
            <h4 className="text-xs text-muted-foreground">
              {group}
              {of.some((v) => v.noncommercial) && ` — ${t('config.noncommercial')}`}
            </h4>
          )}
          <div className="flex flex-wrap gap-2">{of.map(voice)}</div>
        </div>
      ))}
      {source !== null && offer && (
        <div className="flex flex-wrap items-center gap-2">
          <Input
            aria-label={t('config.otherVoice')}
            placeholder={t('config.otherVoice')}
            title={t('config.narratorVoiceTooltip')}
            className="max-w-40"
            value={other}
            onChange={(e) => setOther(e.target.value)}
          />
          {other.trim() && !voices.some((v) => v.id === other.trim()) && voice(named(other.trim()))}
        </div>
      )}
      <p className="min-h-4 text-xs text-muted-foreground">
        {sounding && !sounding.ready && t('chat.voicing')}
        {failure && <VoiceFailureText failure={failure} />}
      </p>
    </section>
  );
};
