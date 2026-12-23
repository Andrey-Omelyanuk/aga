import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Card, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Select } from '@/components/ui/select';
import { EmptyState } from '@/components/ui/tabs';
import { llmApi, type Llm } from '@/models/project';
import { toaster } from '@/utils/toaster';
import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';

export interface LlmListProps {
  connections: Llm[];
  onChanged: () => void;
  /** Создание, правка, удаление и выбор дефолтной LLM — только админу. */
  canEdit?: boolean;
}

interface LlmDraft {
  name: string;
  api_url: string;
  /** Новый ключ. Текущий ключ ядро не отдаёт: пусто — оставить как есть. */
  api_key: string;
  /** Удалить заданный ключ (при правке). */
  clear_key: boolean;
  model_name: string;
  native_tools: boolean;
}

const emptyDraft = (): LlmDraft => ({
  name: '',
  api_url: '',
  api_key: '',
  clear_key: false,
  model_name: '',
  native_tools: true,
});
const fromLlm = (c: Llm): LlmDraft => ({
  name: c.name,
  api_url: c.api_url,
  api_key: '',
  clear_key: false,
  model_name: c.model_name,
  native_tools: c.native_tools,
});

/** Ключ в запросе правки: нет поля — оставить, '' — удалить, иначе — новый. */
export const keyPatch = (d: { api_key: string; clear_key: boolean }) => {
  if (d.clear_key) return { api_key: '' };
  const key = d.api_key.trim();
  return key ? { api_key: key } : {};
};

/** Флажок режима инструментов: нативный function calling или запасной
 *  текстовый (модель пишет команды блоками ```bash). */
const NativeToolsToggle = (props: { checked: boolean; onChange: (v: boolean) => void }) => {
  const { t } = useTranslation();
  return (
    <label
      className="flex items-center gap-2 text-sm"
      title={t('config.nativeToolsTooltip')}
    >
      <input
        type="checkbox"
        checked={props.checked}
        onChange={(e) => props.onChange(e.target.checked)}
      />
      {t('config.toolCalling')}
    </label>
  );
};

/** Подключения к LLM: создание, правка (имя/url/ключ/модель/режим), удаление и
 *  выбор дефолтной LLM (одно из подключений; к нему ходят агенты без своего).
 *  Ключ write-only: показывается только признак «задан»; менять настройки
 *  может только админ (`canEdit`), остальные видят список. */
export const LlmList = observer((props: LlmListProps) => {
  const { t } = useTranslation();
  const { connections, onChanged, canEdit = false } = props;
  const [draft, setDraft] = useState<LlmDraft>(emptyDraft());
  const [editingId, setEditingId] = useState<number | null>(null);
  const [edit, setEdit] = useState<LlmDraft>(emptyDraft());

  const defaultId = connections.find((c) => c.is_default)?.id ?? null;

  const create = async () => {
    if (!draft.name.trim() || !draft.api_url.trim() || !draft.model_name.trim()) return;
    try {
      await llmApi.create({
        name: draft.name.trim(),
        api_url: draft.api_url.trim(),
        api_key: draft.api_key.trim() || null,
        model_name: draft.model_name.trim(),
        native_tools: draft.native_tools,
      });
      toaster.show({ message: t('config.connectionCreated'), intent: 'success' });
      setDraft(emptyDraft());
      onChanged();
    } catch {
      toaster.show({ message: t('config.connectionCreateFailed'), intent: 'danger' });
    }
  };

  const save = async (c: Llm) => {
    if (!edit.name.trim() || !edit.api_url.trim() || !edit.model_name.trim()) return;
    try {
      await llmApi.update(c.id, {
        name: edit.name.trim(),
        api_url: edit.api_url.trim(),
        ...keyPatch(edit),
        model_name: edit.model_name.trim(),
        native_tools: edit.native_tools,
        // В форме их нет, а правка заменяет подключение целиком: без них ядро
        // сбросило бы их на дефолт.
        max_tokens: c.max_tokens ?? null,
        temperature: c.temperature ?? null,
      });
      toaster.show({ message: t('config.connectionSaved'), intent: 'success' });
      setEditingId(null);
      onChanged();
    } catch {
      toaster.show({ message: t('config.connectionSaveFailed'), intent: 'danger' });
    }
  };

  const setDefault = async (llm_id: number | null) => {
    try {
      await llmApi.setDefault(llm_id);
      toaster.show({ message: t('config.defaultLlmUpdated'), intent: 'success' });
      onChanged();
    } catch {
      toaster.show({ message: t('config.defaultLlmUpdateFailed'), intent: 'danger' });
    }
  };

  const remove = async (id: number) => {
    try {
      await llmApi.remove(id);
      toaster.show({ message: t('config.connectionDeleted'), intent: 'success' });
      onChanged();
    } catch {
      toaster.show({ message: t('config.connectionDeleteFailed'), intent: 'danger' });
    }
  };

  return (
    <div>
      {!canEdit && <p className="mb-4 text-sm text-muted-foreground">{t('config.adminOnly')}</p>}
      {canEdit && (
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Input
          placeholder={t('config.name')}
          value={draft.name}
          onChange={(e) => setDraft((d) => ({ ...d, name: e.target.value }))}
          className="max-w-40"
        />
        <Input
          placeholder={t('config.apiUrl')}
          value={draft.api_url}
          onChange={(e) => setDraft((d) => ({ ...d, api_url: e.target.value }))}
          className="max-w-64"
        />
        <Input
          type="password"
          autoComplete="off"
          placeholder={t('config.accessKey')}
          value={draft.api_key}
          onChange={(e) => setDraft((d) => ({ ...d, api_key: e.target.value }))}
          className="max-w-56"
        />
        <Input
          placeholder={t('config.model')}
          value={draft.model_name}
          onChange={(e) => setDraft((d) => ({ ...d, model_name: e.target.value }))}
          className="max-w-40"
        />
        <NativeToolsToggle
          checked={draft.native_tools}
          onChange={(v) => setDraft((d) => ({ ...d, native_tools: v }))}
        />
        <Button onClick={create}>
          {t('config.createConnection')}
        </Button>
      </div>
      )}

      <div className="mb-4 flex items-center gap-2">
        <span className="text-sm text-muted-foreground">{t('config.defaultLlm')}</span>
        <Select
          className="max-w-56"
          disabled={!canEdit}
          value={defaultId != null ? String(defaultId) : ''}
          onChange={(e) => void setDefault(e.target.value ? Number(e.target.value) : null)}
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

      {connections.length === 0 ? (
        <EmptyState>{t('config.noConnections')}</EmptyState>
      ) : (
        connections.map((c) => (
          <Card key={c.id}>
            {editingId === c.id ? (
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  value={edit.name}
                  onChange={(e) => setEdit((d) => ({ ...d, name: e.target.value }))}
                  className="max-w-40"
                />
                <Input
                  value={edit.api_url}
                  onChange={(e) => setEdit((d) => ({ ...d, api_url: e.target.value }))}
                  className="max-w-64"
                />
                <Input
                  type="password"
                  autoComplete="off"
                  placeholder={c.has_api_key ? t('config.keyKeepPlaceholder') : t('config.accessKey')}
                  value={edit.api_key}
                  disabled={edit.clear_key}
                  onChange={(e) => setEdit((d) => ({ ...d, api_key: e.target.value }))}
                  className="max-w-56"
                />
                {c.has_api_key && (
                  <label className="flex items-center gap-1 text-xs text-muted-foreground">
                    <input
                      type="checkbox"
                      checked={edit.clear_key}
                      onChange={(e) => setEdit((d) => ({ ...d, clear_key: e.target.checked }))}
                    />
                    {t('config.clearKey')}
                  </label>
                )}
                <Input
                  value={edit.model_name}
                  onChange={(e) => setEdit((d) => ({ ...d, model_name: e.target.value }))}
                  className="max-w-40"
                />
                <NativeToolsToggle
                  checked={edit.native_tools}
                  onChange={(v) => setEdit((d) => ({ ...d, native_tools: v }))}
                />
                <Button onClick={() => void save(c)}>{t('config.save')}</Button>
                <Button variant="ghost" onClick={() => setEditingId(null)}>
                  {t('config.cancel')}
                </Button>
              </div>
            ) : (
              <>
                <CardTitle>
                  {c.name}
                  {c.is_default && (
                    <Badge variant="secondary" className="ml-2">
                      {t('config.default')}
                    </Badge>
                  )}
                </CardTitle>
                <div className="text-xs text-muted-foreground">{t('config.url')} {c.api_url}</div>
                {c.has_api_key && (
                  <div className="text-xs text-muted-foreground">
                    {t('config.key')} {t('config.keySet')}
                  </div>
                )}
                <div className="text-xs text-muted-foreground">{t('config.modelLabel')} {c.model_name}</div>
                <div className="text-xs text-muted-foreground">
                  {t('config.tools')} {c.native_tools ? t('config.toolCalling') : t('config.textMode')}
                </div>
                {canEdit && (
                  <div className="mt-2 flex gap-2">
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => {
                        setEditingId(c.id);
                        setEdit(fromLlm(c));
                      }}
                    >
                      {t('config.edit')}
                    </Button>
                    <ConfirmButton
                      variant="ghost"
                      size="sm"
                      name={c.name}
                      onConfirm={() => remove(c.id)}
                    >
                      {t('config.delete')}
                    </ConfirmButton>
                  </div>
                )}
              </>
            )}
          </Card>
        ))
      )}
    </div>
  );
});