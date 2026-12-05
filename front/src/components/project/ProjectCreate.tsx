import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { NUMBER, SaveObjectForm, STRING, Variable } from 'mobx-model-ui';
import { Button } from '@/components/ui/button';
import { Select } from '@/components/ui/select';
import { StringInput } from '@/components/core/inputs';
import { Project, type Team } from '@/models/project';
import { useForm } from '@/utils/mobx';
import { toaster } from '@/utils/toaster';

export interface ProjectCreateProps {
  onCreated?: (project: Project) => void;
  /** Команды, которым можно дать проект: те, где состоит автор (админу — все). */
  teams: Team[];
}

const CreateForm = observer(({ onCreated, teams }: ProjectCreateProps) => {
  const { t } = useTranslation();
  const obj = useState(() => new Project())[0];
  const form = useForm(
    () =>
      new SaveObjectForm<Project>(
        obj,
        {
          git_url: new Variable(STRING({ required: true }), { value: '' }),
          // Проект создаётся сразу с командой: её члены в нём работают.
          team_id: new Variable(NUMBER({ required: true }), {
            value: teams.length === 1 ? teams[0].id : undefined,
          }),
        },
        (project) => {
          toaster.show({ message: t('projects.added'), intent: 'success' });
          onCreated?.(project as Project);
        },
        () => toaster.show({ message: t('projects.addError'), intent: 'danger' }),
      ),
  );

  const submit = async () => {
    await form.submit();
  };

  return (
    <div className="mb-4 flex items-center gap-2">
      <StringInput
        input={form.inputs.git_url}
        placeholder={t('projects.gitUrlPlaceholder')}
        onPressEnter={submit}
      />
      <Select
        className="max-w-48"
        aria-label={t('projects.team')}
        value={form.inputs.team_id.value != null ? String(form.inputs.team_id.value) : ''}
        onChange={(e) => form.inputs.team_id.set(e.target.value ? Number(e.target.value) : undefined)}
      >
        <option value="">{t('projects.selectTeam')}</option>
        {teams.map((team) => (
          <option key={team.id} value={String(team.id)}>
            {team.name}
          </option>
        ))}
      </Select>
      <Button onClick={submit} disabled={form.isLoading}>
        {t('projects.addProject')}
      </Button>
    </div>
  );
});

export const ProjectCreate = observer((props: ProjectCreateProps) => {
  // nonce пересоздаёт форму после успешного создания — чтобы в форме был
  // новый пустой объект, а не уже сохранённый (иначе следующий submit
  // обновил бы предыдущий проект вместо создания нового).
  const [nonce, setNonce] = useState(0);
  return (
    <CreateForm
      key={nonce}
      teams={props.teams}
      onCreated={(project) => {
        setNonce((n) => n + 1);
        props.onCreated?.(project);
      }}
    />
  );
});