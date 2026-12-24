import { useState, type FormEvent } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';

interface NameFormProps {
  label: string;
  button: string;
  /** Текущее имя, если форма переименовывает; без него — создаёт. */
  current?: string;
  /** Получает имя без пробелов по краям, возвращает, удалось ли. */
  onSubmit: (name: string) => Promise<boolean>;
}

/** Поле имени с кнопкой: создание (столбиком, после успеха поле очищается) или
 *  переименование (в строку). Пустое и прежнее имя не отправить. */
export const NameForm = ({ label, button, current, onSubmit }: NameFormProps) => {
  const [name, setName] = useState(current ?? '');
  const [busy, setBusy] = useState(false);
  const creating = current === undefined;
  const trimmed = name.trim();
  const ready = !!trimmed && trimmed !== current && !busy;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready) return;
    setBusy(true);
    const done = await onSubmit(trimmed);
    setBusy(false);
    if (done && creating) setName('');
  };

  return (
    <form className={creating ? 'flex flex-col gap-1.5' : 'flex items-center gap-2'} onSubmit={submit}>
      <Input
        className={creating ? 'flex-none' : 'min-w-0 max-w-72'}
        placeholder={label}
        aria-label={label}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <Button type="submit" variant={creating ? 'primary' : 'outline'} size="sm" disabled={!ready}>
        {button}
      </Button>
    </form>
  );
};
