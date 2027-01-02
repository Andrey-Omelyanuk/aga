import { useState, type FormEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Card, CardTitle } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Input } from '@/components/ui/input';

// Общее у подключений к LLM и MCP-серверам: ключ write-only, форма создания
// она же форма правки, карточка со сведениями.

export interface KeyDraft {
  /** Новый ключ. Текущий ключ ядро не отдаёт: пусто — оставить как есть. */
  api_key: string;
  /** Удалить заданный ключ (при правке). */
  clear_key: boolean;
}

export const emptyKey: KeyDraft = { api_key: '', clear_key: false };

/** Ключ в запросе: нет поля — оставить, '' — удалить, иначе — новый. */
export const keyPatch = (d: KeyDraft) => {
  if (d.clear_key) return { api_key: '' };
  const key = d.api_key.trim();
  return key ? { api_key: key } : {};
};

interface KeyFieldProps {
  draft: KeyDraft;
  onChange: (patch: Partial<KeyDraft>) => void;
  /** Ключ уже задан: пустое поле его оставит, флажок — удалит. */
  isSet: boolean;
  placeholder: string;
}

export const KeyField = ({ draft, onChange, isSet, placeholder }: KeyFieldProps) => {
  const { t } = useTranslation();
  return (
    <>
      <Input
        type="password"
        autoComplete="off"
        placeholder={isSet ? t('config.keyKeepPlaceholder') : placeholder}
        value={draft.api_key}
        disabled={draft.clear_key}
        onChange={(e) => onChange({ api_key: e.target.value })}
        className="max-w-56"
      />
      {isSet && (
        <label className="flex items-center gap-1 text-xs text-muted-foreground">
          <input
            type="checkbox"
            checked={draft.clear_key}
            onChange={(e) => onChange({ clear_key: e.target.checked })}
          />
          {t('config.clearKey')}
        </label>
      )}
    </>
  );
};

interface ConnectionFormProps {
  button: string;
  ready: boolean;
  onSubmit: () => Promise<unknown>;
  /** Есть — это правка, её можно отменить. */
  onCancel?: () => void;
  children: ReactNode;
}

/** Поля подключения в строку и кнопка. */
export const ConnectionForm = ({ button, ready, onSubmit, onCancel, children }: ConnectionFormProps) => {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    await onSubmit();
    setBusy(false);
  };
  return (
    <form className="flex flex-wrap items-center gap-2" onSubmit={submit}>
      {children}
      <Button type="submit" disabled={!ready || busy}>
        {button}
      </Button>
      {onCancel && (
        <Button type="button" variant="ghost" onClick={onCancel}>
          {t('config.cancel')}
        </Button>
      )}
    </form>
  );
};

interface ConnectionCardProps {
  name: string;
  /** Пометка рядом с именем. */
  mark?: ReactNode;
  hasKey: boolean;
  /** Края ключа (`sk-proj-9f3c…a1b2`): по ним админ узнаёт, какой ключ задан. */
  keyHint?: string | null;
  canEdit: boolean;
  onRemove: () => Promise<unknown>;
  /** Форма правки; `close` возвращает к сведениям. */
  form: (close: () => void) => ReactNode;
  /** Свои кнопки перед «Изменить» и «Удалить». */
  actions?: ReactNode;
  /** Сведения построчно. */
  children: ReactNode;
}

/** Подключение: сведения с кнопками, по «Изменить» — форма на их месте. */
export const ConnectionCard = (props: ConnectionCardProps) => {
  const { name, mark, hasKey, keyHint, canEdit, onRemove, form, actions, children } = props;
  const { t } = useTranslation();
  const [editing, setEditing] = useState(false);
  if (editing) return <Card>{form(() => setEditing(false))}</Card>;
  return (
    <Card>
      <CardTitle>
        {name}
        {mark}
      </CardTitle>
      <div className="text-xs text-muted-foreground">
        {children}
        {hasKey && (
          <div>
            {t('config.key')} {keyHint ? <code>{keyHint}</code> : t('config.keySet')}
          </div>
        )}
      </div>
      <div className="mt-2 flex gap-2 empty:hidden">
        {actions}
        {canEdit && (
          <>
            <Button variant="outline" size="sm" onClick={() => setEditing(true)}>
              {t('config.edit')}
            </Button>
            <ConfirmButton variant="ghost" size="sm" name={name} onConfirm={onRemove}>
              {t('config.delete')}
            </ConfirmButton>
          </>
        )}
      </div>
    </Card>
  );
};
