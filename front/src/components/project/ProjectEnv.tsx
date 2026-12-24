import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta } from '@/components/ui/card';
import { ConfirmButton } from '@/components/ui/ConfirmButton';
import { Input } from '@/components/ui/input';
import { SecretTextarea } from '@/components/ui/secret-textarea';
import { Textarea } from '@/components/ui/textarea';
import {
  projectApi,
  type EnvNotice,
  type ProjectVar,
  type StationEnv,
  type StationVarState,
} from '@/models/project';
import { formatDateTime } from '@/utils/dates';
import { useAction } from '@/utils/useAction';

export interface ProjectEnvProps {
  projectId: number;
  /** Переменные задают и удаляют члены команды проекта. */
  canSetVariables: boolean;
  /** Секреты — только админ. */
  canSetSecrets: boolean;
}

/** Поле значения: многострочное (ключи, PEM, JSON), у секрета — скрытое. */
const ValueInput = ({
  secret,
  label,
  value,
  onChange,
}: {
  secret: boolean;
  label: string;
  value: string;
  onChange: (value: string) => void;
}) => {
  const { t } = useTranslation();
  const Field = secret ? SecretTextarea : Textarea;
  return (
    <Field
      className="min-h-9 min-w-48 flex-1"
      rows={1}
      aria-label={label}
      placeholder={t('projects.varValue')}
      value={value}
      onChange={(e) => onChange(e.target.value)}
    />
  );
};

/** Форма «имя = значение» для новой переменной или секрета. */
const VarForm = ({
  label,
  secret,
  onSubmit,
}: {
  label: string;
  secret: boolean;
  onSubmit: (name: string, value: string) => Promise<boolean>;
}) => {
  const { t } = useTranslation();
  const [name, setName] = useState('');
  const [value, setValue] = useState('');
  return (
    <div className="flex flex-wrap items-start gap-2">
      <Input
        className="max-w-48"
        aria-label={`${label}: ${t('projects.varName')}`}
        placeholder={t('projects.varName')}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <ValueInput secret={secret} label={`${label}: ${t('projects.varValue')}`} value={value} onChange={setValue} />
      <Button
        variant="secondary"
        disabled={!name.trim()}
        onClick={async () => {
          if (await onSubmit(name.trim(), value)) {
            setName('');
            setValue('');
          }
        }}
      >
        {label}
      </Button>
    </div>
  );
};

/** Строка переменной: значение (секрет — по «Показать», и только у админа),
 *  автор последней правки, состояние на станциях, правка и удаление. */
const VarRow = ({
  item,
  stations,
  canEdit,
  onSave,
  onDelete,
}: {
  item: ProjectVar;
  stations: Array<{ station: number; state: StationVarState }>;
  canEdit: boolean;
  onSave: (value: string) => Promise<boolean>;
  onDelete: () => void;
}) => {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  const hidden = item.is_secret && !shown;
  const stateLabels: Record<StationVarState, string> = {
    current: t('projects.onStation.current'),
    stale: t('projects.onStation.stale'),
    missing: t('projects.onStation.missing'),
    deleted: t('projects.onStation.deleted'),
    other_project: t('projects.onStation.otherProject'),
    unknown_project: t('projects.onStation.unknownProject'),
  };

  return (
    <li className="border-t border-border py-2 first:border-t-0" data-testid={`project-var-${item.name}`}>
      <div className="flex flex-wrap items-center gap-2">
        <code className="font-medium">{item.name}</code>
        {item.is_secret && <Badge variant="warn">{t('projects.secret')}</Badge>}
        <span className="flex-1" />
        {item.is_secret && item.value != null && (
          <Button variant="ghost" size="sm" onClick={() => setShown((v) => !v)}>
            {shown ? t('projects.hideValue') : t('projects.showValue')}
          </Button>
        )}
        {canEdit && draft === null && (
          <Button
            variant="ghost"
            size="sm"
            // Секрет вводят заново: прежнее значение на экран не выводим.
            onClick={() => setDraft(item.is_secret ? '' : (item.value ?? ''))}
          >
            {t('projects.changeValue')}
          </Button>
        )}
        {canEdit && (
          <ConfirmButton variant="ghost" size="sm" name={item.name} onConfirm={onDelete}>
            {t('common.delete')}
          </ConfirmButton>
        )}
      </div>
      {draft === null ? (
        <pre className="whitespace-pre-wrap break-all font-mono text-xs text-muted-foreground">
          {hidden ? '•••' : item.value}
        </pre>
      ) : (
        <div className="mt-1 flex flex-wrap items-start gap-2">
          <ValueInput
            secret={item.is_secret}
            label={`${item.name}: ${t('projects.varValue')}`}
            value={draft}
            onChange={setDraft}
          />
          <Button
            variant="secondary"
            onClick={async () => {
              if (await onSave(draft)) setDraft(null);
            }}
          >
            {t('common.save')}
          </Button>
          <Button variant="ghost" onClick={() => setDraft(null)}>
            {t('common.cancel')}
          </Button>
        </div>
      )}
      <div className="mt-1 flex flex-wrap items-center gap-1 text-xs text-muted-foreground">
        <span className="mr-1">
          {item.updated_by && `@${item.updated_by}, `}
          {formatDateTime(item.updated_at)}
        </span>
        {stations.map(({ station, state }) => (
          <Badge key={station} variant={state === 'current' ? 'ok' : 'warn'}>
            space-{station}: {stateLabels[state]}
          </Badge>
        ))}
      </div>
    </li>
  );
};

/** Переменные окружения и секреты проекта. Переменные видны всем, значения
 *  секретов — только админу. На станции новые значения приносит агент-админ:
 *  страница показывает, где они ещё прежние, и предупреждает, если сообщение
 *  об изменении до него не дойдёт. */
export const ProjectEnv = ({ projectId, canSetVariables, canSetSecrets }: ProjectEnvProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [vars, setVars] = useState<ProjectVar[] | null>(null);
  const [stations, setStations] = useState<StationEnv[]>([]);
  const [failed, setFailed] = useState(false);
  const [notice, setNotice] = useState<EnvNotice>('sent');

  const load = useCallback(async () => {
    try {
      const [list, onStations] = await Promise.all([projectApi.env(projectId), projectApi.envStations(projectId)]);
      setVars(list);
      setStations(onStations);
      setFailed(false);
    } catch {
      setFailed(true);
    }
  }, [projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  const change = async (action: () => Promise<{ notice: EnvNotice }>, ok: string, fail: string) => {
    const done = await act(async () => setNotice((await action()).notice), ok, fail);
    if (done) await load();
    return done;
  };
  const save = (secret: boolean, name: string, value: string) =>
    change(
      () => (secret ? projectApi.setSecret : projectApi.setVariable)(projectId, name, value),
      'projects.varSaved',
      'projects.varError',
    );
  const remove = (secret: boolean, name: string) =>
    change(
      () => (secret ? projectApi.deleteSecret : projectApi.deleteVariable)(projectId, name),
      'projects.varDeleted',
      'projects.varDeleteError',
    );

  const leftovers = stations.flatMap((s) =>
    s.vars.filter((v) => v.state === 'deleted').map((v) => ({ station: s.workstation_id, name: v.name })),
  );

  return (
    <div className="text-sm" data-testid={`project-env-${projectId}`}>
      {notice !== 'sent' && (
        <Card role="status" className="border-amber-500/40 bg-amber-500/10">
          {notice === 'no_chat' ? t('projects.noticeNoChat') : t('projects.noticeNoAgent')}
        </Card>
      )}
      <Card>
        <CardMeta>{t('projects.env')}</CardMeta>
        {failed ? (
          <div className="mt-2 flex items-center gap-2 text-destructive">
            {t('projects.envLoadError')}
            <Button variant="outline" size="sm" onClick={() => void load()}>
              {t('projects.retry')}
            </Button>
          </div>
        ) : vars === null ? (
          <div className="mt-2 text-muted-foreground">{t('common.loading')}</div>
        ) : vars.length === 0 ? (
          <div className="mt-2 text-muted-foreground">{t('projects.envEmpty')}</div>
        ) : (
          <ul className="mt-1">
            {vars.map((v) => (
              <VarRow
                key={v.name}
                item={v}
                stations={stations.flatMap((s) =>
                  s.vars
                    .filter((sv) => sv.name === v.name)
                    .map((sv) => ({ station: s.workstation_id, state: sv.state })),
                )}
                canEdit={v.is_secret ? canSetSecrets : canSetVariables}
                onSave={(value) => save(v.is_secret, v.name, value)}
                onDelete={() => void remove(v.is_secret, v.name)}
              />
            ))}
          </ul>
        )}
        {leftovers.length > 0 && (
          <div className="mt-2 border-t border-border pt-2 text-xs text-muted-foreground">
            {t('projects.leftovers')}{' '}
            {leftovers.map((l) => (
              <Badge key={`${l.station}-${l.name}`} variant="warn">
                space-{l.station}: {l.name}
              </Badge>
            ))}
          </div>
        )}
      </Card>
      {(canSetVariables || canSetSecrets) && (
        <Card className="space-y-2">
          {canSetVariables && (
            <VarForm
              label={t('projects.setVariable')}
              secret={false}
              onSubmit={(name, value) => save(false, name, value)}
            />
          )}
          {canSetSecrets && (
            <VarForm label={t('projects.setSecret')} secret onSubmit={(name, value) => save(true, name, value)} />
          )}
          <p className="text-xs text-muted-foreground">{t('projects.envHint')}</p>
        </Card>
      )}
    </div>
  );
};
