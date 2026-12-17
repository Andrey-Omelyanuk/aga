import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { errorText, projectApi, type ProjectVar } from '@/models/project';
import { toaster } from '@/utils/toaster';

export interface ProjectEnvProps {
  projectId: number;
  /** Переменные задают члены команды проекта. */
  canSetVariables: boolean;
  /** Секреты задаёт только админ. */
  canSetSecrets: boolean;
}

/** Форма «имя = значение» для переменной или секрета. */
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
    <div className="flex flex-wrap items-center gap-2">
      <Input
        className="max-w-40"
        aria-label={`${label}: ${t('projects.varName')}`}
        placeholder={t('projects.varName')}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <Input
        className="max-w-56"
        type={secret ? 'password' : 'text'}
        aria-label={`${label}: ${t('projects.varValue')}`}
        placeholder={t('projects.varValue')}
        value={value}
        onChange={(e) => setValue(e.target.value)}
      />
      <Button
        variant="secondary"
        onClick={async () => {
          if (name.trim() && (await onSubmit(name.trim(), value))) {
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

/** Переменные окружения и секреты проекта: переменные видны всем, значения
 *  секретов — только админу (остальным только имя). На станциях проекта новые
 *  значения появляются после передачи агентом-админом и перезапуска станции. */
export const ProjectEnv = ({ projectId, canSetVariables, canSetSecrets }: ProjectEnvProps) => {
  const { t } = useTranslation();
  const [vars, setVars] = useState<ProjectVar[]>([]);

  const load = useCallback(async () => {
    try {
      setVars(await projectApi.env(projectId));
    } catch {
      setVars([]);
    }
  }, [projectId]);

  useEffect(() => {
    void load();
  }, [load]);

  const save = (secret: boolean) => async (name: string, value: string) => {
    try {
      await (secret ? projectApi.setSecret : projectApi.setVariable)(projectId, name, value);
      toaster.show({ message: t('projects.varSaved'), intent: 'success' });
      await load();
      return true;
    } catch (e) {
      const reason = errorText(e);
      toaster.show({ message: reason ? `${t('projects.varError')}: ${reason}` : t('projects.varError'), intent: 'danger' });
      return false;
    }
  };

  return (
    <div className="space-y-1.5 text-sm" data-testid={`project-env-${projectId}`}>
      {vars.length === 0 ? (
        <div className="text-muted-foreground">{t('projects.envEmpty')}</div>
      ) : (
        <ul>
          {vars.map((v) => (
            <li key={v.name} className="flex items-center gap-2">
              <code>{v.name}</code>
              {v.is_secret ? (
                <>
                  <Badge variant="warn">{t('projects.secret')}</Badge>
                  {v.value != null && <code className="text-muted-foreground">= {v.value}</code>}
                </>
              ) : (
                <code className="text-muted-foreground">= {v.value}</code>
              )}
            </li>
          ))}
        </ul>
      )}
      {canSetVariables && <VarForm label={t('projects.setVariable')} secret={false} onSubmit={save(false)} />}
      {canSetSecrets && <VarForm label={t('projects.setSecret')} secret onSubmit={save(true)} />}
    </div>
  );
};
