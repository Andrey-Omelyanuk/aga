import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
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
  const { act } = useAction();
  const [draft, setDraft] = useState(() => draftOf(llm));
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

  const save = async () => {
    const done = llm
      ? await act(() => llmApi.update(llm.id, payload), 'config.connectionSaved', 'config.connectionSaveFailed')
      : await act(() => llmApi.create(payload), 'config.connectionCreated', 'config.connectionCreateFailed');
    if (!done) return;
    setDraft(draftOf(llm));
    onSaved();
  };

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

/** Подключения к LLM: создание, правка (имя/url/ключ/модель/режим), удаление и
 *  выбор дефолтной LLM (одно из подключений; к нему ходят агенты без своего).
 *  Менять настройки может только админ (`canEdit`), остальные видят список. */
export const LlmList = observer(({ connections, onChanged, canEdit = false }: LlmListProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const defaultId = connections.find((c) => c.is_default)?.id;

  const run = async (action: () => Promise<unknown>, ok: string, fail: string) => {
    if (await act(action, ok, fail)) onChanged();
  };
  const setDefault = (id: string) =>
    run(
      () => llmApi.setDefault(id ? Number(id) : null),
      'config.defaultLlmUpdated',
      'config.defaultLlmUpdateFailed',
    );

  return (
    <div>
      <div className="mb-4">
        {canEdit ? (
          <LlmForm onSaved={onChanged} />
        ) : (
          <p className="text-sm text-muted-foreground">{t('config.adminOnly')}</p>
        )}
      </div>

      <div className="mb-4 flex items-center gap-2">
        <span className="text-sm text-muted-foreground">{t('config.defaultLlm')}</span>
        <Select
          className="max-w-56"
          disabled={!canEdit}
          value={String(defaultId ?? '')}
          onChange={(e) => void setDefault(e.target.value)}
          title={t('config.defaultLlmTooltip')}
        >
          <option value="">{t('config.none')}</option>
          {connections.map((c) => (
            <option key={c.id} value={String(c.id)}>
              {c.name}
            </option>
          ))}
        </Select>
      </div>

      {connections.length === 0 && <EmptyState>{t('config.noConnections')}</EmptyState>}
      {connections.map((c) => (
        <ConnectionCard
          key={c.id}
          name={c.name}
          mark={
            c.is_default && (
              <Badge variant="secondary" className="ml-2">
                {t('config.default')}
              </Badge>
            )
          }
          hasKey={c.has_api_key}
          canEdit={canEdit}
          onRemove={() => run(() => llmApi.remove(c.id), 'config.connectionDeleted', 'config.connectionDeleteFailed')}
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
