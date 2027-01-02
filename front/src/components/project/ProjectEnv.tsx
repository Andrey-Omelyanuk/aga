import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { TechDetails } from '@/components/core/TechDetails';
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
  type StationVarState,
} from '@/models/project';
import { formatDateTime } from '@/utils/dates';
import { useAction } from '@/utils/useAction';
import { useLoad } from '@/utils/useLoad';

export interface ProjectEnvProps {
  projectId: number;
  /** Переменные задают и удаляют члены команды проекта. */
  canSetVariables: boolean;
  /** Секреты — только админ. */
  canSetSecrets: boolean;
  /** Станции админ видит у каждой переменной, участник — в «Технических деталях». */
  isAdmin: boolean;
}

interface OnStation {
  station: number;
  state: StationVarState;
}

/** На каких станциях какое значение переменной. */
const StationBadges = ({ stations }: { stations: OnStation[] }) => {
  const { t } = useTranslation();
  const labels: Record<StationVarState, string> = {
    current: t('projects.onStation.current'),
    stale: t('projects.onStation.stale'),
    missing: t('projects.onStation.missing'),
    deleted: t('projects.onStation.deleted'),
    other_project: t('projects.onStation.otherProject'),
  };
  return stations.map(({ station, state }) => (
    <Badge key={station} variant={state === 'current' ? 'ok' : 'warn'}>
      space-{station}: {labels[state]}
    </Badge>
  ));
};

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
 *  автор последней правки, действует ли значение, правка и удаление. */
const VarRow = ({
  item,
  stations,
  isAdmin,
  canEdit,
  onSave,
  onDelete,
}: {
  item: ProjectVar;
  stations: OnStation[];
  isAdmin: boolean;
  canEdit: boolean;
  onSave: (value: string) => Promise<boolean>;
  onDelete: () => void;
}) => {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);
  const hidden = item.is_secret && !shown;
  // Проекта ещё нет ни на одной станции — значение никуда не дошло.
  const applied = stations.length > 0 && stations.every(({ state }) => state === 'current');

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
        {isAdmin ? (
          <StationBadges stations={stations} />
        ) : (
          <Badge variant={applied ? 'ok' : 'warn'}>
            {applied ? t('projects.applied') : t('projects.notApplied')}
          </Badge>
        )}
      </div>
    </li>
  );
};

/** Переменные окружения и секреты проекта. Переменные видны всем, значения
 *  секретов — только админу. На станции новые значения приносит бот-админ:
 *  страница показывает, применены ли они, и предупреждает, если сообщение
 *  об изменении до него не дойдёт. */
export const ProjectEnv = ({ projectId, canSetVariables, canSetSecrets, isAdmin }: ProjectEnvProps) => {
  const { t } = useTranslation();
  const { act } = useAction();
  const [notice, setNotice] = useState<EnvNotice>('sent');

  const { data, failed, reload } = useLoad(async () => {
    const [vars, stations] = await Promise.all([projectApi.env(projectId), projectApi.envStations(projectId)]);
    return { vars, stations };
  }, [projectId]);
  const { vars = null, stations = [] } = data ?? {};

  const change = async (action: () => Promise<{ notice: EnvNotice }>, ok: string, fail: string) => {
    const done = await act(async () => setNotice((await action()).notice), ok, fail);
    if (done) await reload();
    return done;
  };
  const save = (secret: boolean, name: string, value: string) =>
    change(() => projectApi.setVar(projectId, secret, name, value), 'projects.varSaved', 'projects.varError');
  const remove = (secret: boolean, name: string) =>
    change(() => projectApi.deleteVar(projectId, secret, name), 'projects.varDeleted', 'projects.varDeleteError');

  const onStations = (name: string): OnStation[] =>
    stations.flatMap((s) =>
      s.vars.filter((v) => v.name === name).map((v) => ({ station: s.workstation_id, state: v.state })),
    );
  const leftovers = stations.flatMap((s) =>
    s.vars.filter((v) => v.state === 'deleted').map((v) => ({ station: s.workstation_id, name: v.name })),
  );
  const leftoverNames = [...new Set(leftovers.map((l) => l.name))];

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
            <Button variant="outline" size="sm" onClick={() => void reload()}>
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
                stations={onStations(v.name)}
                isAdmin={isAdmin}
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
            {isAdmin
              ? leftovers.map((l) => (
                  <Badge key={`${l.station}-${l.name}`} variant="warn">
                    space-{l.station}: {l.name}
                  </Badge>
                ))
              : leftoverNames.map((name) => (
                  <Badge key={name} variant="warn">
                    {name}
                  </Badge>
                ))}
          </div>
        )}
        {!isAdmin && stations.length > 0 && (
          <TechDetails of="env">
            <ul className="space-y-1">
              {[...(vars ?? []).map((v) => v.name), ...leftoverNames].map((name) => (
                <li key={name} className="flex flex-wrap items-center gap-1">
                  <code className="mr-1 text-xs">{name}</code>
                  <StationBadges stations={onStations(name)} />
                </li>
              ))}
            </ul>
          </TechDetails>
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
