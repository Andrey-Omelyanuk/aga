import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { llmApi, type Llm } from '@/models/project';
import { useAction } from '@/utils/useAction';
import { ConnectionCard, ConnectionForm, emptyKey, KeyField, keyPatch } from './connection';

export interface LlmListProps {
  connections: Llm[];
  onChanged: () => void;
  /** Создание, правка, удаление и выбор дефолтной LLM — только админу. */
  canEdit?: boolean;
}

interface LlmFormProps {
  /** Подключение, которое правим; нет — создаём новое. */
  llm?: Llm;
  onSaved: () => void;
  onCancel?: () => void;
}

const draftOf = (llm?: Llm) => ({
  name: llm?.name ?? '',
  api_url: llm?.api_url ?? '',
  model_name: llm?.model_name ?? '',
  native_tools: llm?.native_tools ?? true,
  ...emptyKey,
});

const LlmForm = ({ llm, onSaved, onCancel }: LlmFormProps) => {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(() => draftOf(llm));
  const { act } = useAction(() => {
    setDraft(draftOf(llm));
    onSaved();
  });
  const change = (patch: Partial<typeof draft>) => setDraft((d) => ({ ...d, ...patch }));

  const payload = {
    name: draft.name.trim(),
    api_url: draft.api_url.trim(),
    ...keyPatch(draft),
    model_name: draft.model_name.trim(),
    native_tools: draft.native_tools,
    // В форме их нет, а правка заменяет подключение целиком: без них ядро
    // сбросило бы их на дефолт.
    max_tokens: llm?.max_tokens ?? null,
    temperature: llm?.temperature ?? null,
  };

  const save = () =>
    llm
      ? act(() => llmApi.update(llm.id, payload), 'config.connectionSaved', 'config.connectionSaveFailed')
      : act(() => llmApi.create(payload), 'config.connectionCreated', 'config.connectionCreateFailed');

  return (
    <ConnectionForm
      button={t(llm ? 'config.save' : 'config.createConnection')}
      ready={!!payload.name && !!payload.api_url && !!payload.model_name}
      onSubmit={save}
      onCancel={onCancel}
    >
      <Input
        placeholder={t('config.name')}
        value={draft.name}
        onChange={(e) => change({ name: e.target.value })}
        className="max-w-40"
      />
      <Input
        placeholder={t('config.apiUrl')}
        value={draft.api_url}
        onChange={(e) => change({ api_url: e.target.value })}
        className="max-w-64"
      />
      <KeyField
        draft={draft}
        onChange={change}
        isSet={llm?.has_api_key ?? false}
        placeholder={t('config.accessKey')}
      />
      <Input
        placeholder={t('config.model')}
        value={draft.model_name}
        onChange={(e) => change({ model_name: e.target.value })}
        className="max-w-40"
      />
      {/* Нативный function calling или запасной текстовый режим (модель пишет
          команды блоками ```bash). */}
      <label className="flex items-center gap-2 text-sm" title={t('config.nativeToolsTooltip')}>
        <input
          type="checkbox"
          checked={draft.native_tools}
          onChange={(e) => change({ native_tools: e.target.checked })}
        />
        {t('config.toolCalling')}
      </label>
    </ConnectionForm>
  );
};

interface LlmChoiceProps {
  label: string;
  tooltip: string;
  /** Что работает, когда подключение не выбрано. */
  none: string;
  connections: Llm[];
  chosen?: Llm;
  disabled: boolean;
  onChoose: (id: number | null) => void;
}

/** Выбор одного из подключений или никакого. */
const LlmChoice = ({ label, tooltip, none, connections, chosen, disabled, onChoose }: LlmChoiceProps) => (
  <label className="flex items-center gap-2 text-sm text-muted-foreground" title={tooltip}>
    {label}
    <Select
      className="max-w-56"
      disabled={disabled}
      value={String(chosen?.id ?? '')}
      onChange={(e) => onChoose(e.target.value ? Number(e.target.value) : null)}
    >
      <option value="">{none}</option>
      {connections.map((c) => (
        <option key={c.id} value={String(c.id)}>
          {c.name}
        </option>
      ))}
    </Select>
  </label>
);

interface NarratorFormProps {
  connections: Llm[];
  chosen?: Llm;
  disabled: boolean;
  onSaved: () => void;
}

/** Чем озвучивать ответы: подключение и голос — вместе, без голоса сервис не
 *  читает, а какие у него есть, не говорит. */
const NarratorForm = ({ connections, chosen, disabled, onSaved }: NarratorFormProps) => {
  const { t } = useTranslation();
  const [id, setId] = useState<number | null>(chosen?.id ?? null);
  const [voice, setVoice] = useState(chosen?.narrator_voice ?? '');
  const { act, busy } = useAction(onSaved);
  const name = id === null ? '' : voice.trim();
  const changed = id !== (chosen?.id ?? null) || name !== (chosen?.narrator_voice ?? '');
  const save = () =>
    act(() => llmApi.setNarrator(id, name), 'config.narratorLlmUpdated', 'config.narratorLlmUpdateFailed');

  return (
    <form
      className="flex flex-wrap items-center gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <LlmChoice
        label={t('config.narratorLlm')}
        tooltip={t('config.narratorLlmTooltip')}
        none={t('config.narratorLocal')}
        connections={connections}
        chosen={connections.find((c) => c.id === id)}
        disabled={disabled}
        onChoose={setId}
      />
      {id !== null && (
        <Input
          aria-label={t('config.narratorVoice')}
          placeholder={t('config.narratorVoice')}
          title={t('config.narratorVoiceTooltip')}
          className="max-w-40"
          disabled={disabled}
          value={voice}
          onChange={(e) => setVoice(e.target.value)}
        />
      )}
      {!disabled && changed && (
        <Button type="submit" size="sm" variant="outline" disabled={busy || (id !== null && !name)}>
          {t('config.save')}
        </Button>
      )}
    </form>
  );
};

/** Подключения к LLM: создание, правка (имя/url/ключ/модель/режим), удаление и
 *  выбор — дефолтной LLM (к ней ходят агенты без своего подключения), той, что
 *  расшифровывает голос, и той, что озвучивает ответы.
 *  Менять настройки может только админ (`canEdit`), остальные видят список. */
export const LlmList = observer(({ connections, onChanged, canEdit = false }: LlmListProps) => {
  const { t } = useTranslation();
  const { act } = useAction(onChanged);

  const setDefault = (id: number | null) =>
    act(() => llmApi.setDefault(id), 'config.defaultLlmUpdated', 'config.defaultLlmUpdateFailed');
  const setSpeech = (id: number | null) =>
    act(() => llmApi.setSpeech(id), 'config.speechLlmUpdated', 'config.speechLlmUpdateFailed');
  const narrator = connections.find((c) => c.narrator_voice);

  return (
    <div>
      <div className="mb-4">
        {canEdit ? (
          <LlmForm onSaved={onChanged} />
        ) : (
          <p className="text-sm text-muted-foreground">{t('config.adminOnly')}</p>
        )}
      </div>

      <div className="mb-4 flex flex-wrap gap-x-6 gap-y-2">
        <LlmChoice
          label={t('config.defaultLlm')}
          tooltip={t('config.defaultLlmTooltip')}
          none={t('config.none')}
          connections={connections}
          chosen={connections.find((c) => c.is_default)}
          disabled={!canEdit}
          onChoose={(id) => void setDefault(id)}
        />
        <LlmChoice
          label={t('config.speechLlm')}
          tooltip={t('config.speechLlmTooltip')}
          none={t('config.speechLocal')}
          connections={connections}
          chosen={connections.find((c) => c.is_speech)}
          disabled={!canEdit}
          onChoose={(id) => void setSpeech(id)}
        />
        <NarratorForm
          // Выбор сменился — форма начинает с него.
          key={`${narrator?.id}-${narrator?.narrator_voice}`}
          connections={connections}
          chosen={narrator}
          disabled={!canEdit}
          onSaved={onChanged}
        />
      </div>

      {connections.length === 0 && <EmptyState>{t('config.noConnections')}</EmptyState>}
      {connections.map((c) => (
        <ConnectionCard
          key={c.id}
          name={c.name}
          mark={
            <>
              {c.is_default && (
                <Badge variant="secondary" className="ml-2">
                  {t('config.default')}
                </Badge>
              )}
              {c.is_speech && (
                <Badge variant="secondary" className="ml-2">
                  {t('config.speech')}
                </Badge>
              )}
              {c.narrator_voice && (
                <Badge variant="secondary" className="ml-2">
                  {t('config.narrator')} {c.narrator_voice}
                </Badge>
              )}
            </>
          }
          hasKey={c.has_api_key}
          canEdit={canEdit}
          onRemove={() => act(() => llmApi.remove(c.id), 'config.connectionDeleted', 'config.connectionDeleteFailed')}
          form={(close) => (
            <LlmForm
              llm={c}
              onCancel={close}
              onSaved={() => {
                close();
                onChanged();
              }}
            />
          )}
        >
          <div>
            {t('config.url')} {c.api_url}
          </div>
          <div>
            {t('config.modelLabel')} {c.model_name}
          </div>
          <div>
            {t('config.tools')} {t(c.native_tools ? 'config.toolCalling' : 'config.textMode')}
          </div>
        </ConnectionCard>
      ))}
    </div>
  );
});
