import { useState, type FormEvent } from 'react';
import { isAxiosError } from 'axios';
import { observer } from 'mobx-react-lite';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Link } from '@/components/ui/link';
import me from '@/services/me';

/** Отправка формы входа: повторный клик не уходит, отказ — текстом под полями. */
function useSubmit() {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async (action: () => Promise<void>, reason: (e: unknown) => string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(reason(e));
    } finally {
      setBusy(false);
    }
  };
  return { error, setError, busy, submit };
}

interface FieldProps {
  label: string;
  value: string;
  onChange: (value: string) => void;
  autoComplete: string;
  type?: string;
  autoFocus?: boolean;
}

const Field = ({ label, onChange, type = 'text', ...rest }: FieldProps) => (
  <Input
    type={type}
    placeholder={label}
    aria-label={label}
    onChange={(e) => onChange(e.target.value)}
    {...rest}
  />
);

const FormError = ({ text }: { text: string | null }) =>
  text && (
    <div role="alert" className="text-sm text-destructive">
      {text}
    </div>
  );

/** Вход по логину и паролю локальной учётки из БД. */
const SignInForm = () => {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const { error, busy, submit } = useSubmit();
  const ready = Boolean(username.trim() && password) && !busy;

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!ready) return;
    void submit(
      () => me.loginLocal(username.trim(), password),
      () => 'Неверный логин или пароль',
    );
  };

  return (
    <form onSubmit={onSubmit} className="flex w-72 flex-col gap-2">
      <Field label="Логин" autoComplete="username" value={username} onChange={setUsername} autoFocus />
      <Field
        label="Пароль"
        type="password"
        autoComplete="current-password"
        value={password}
        onChange={setPassword}
      />
      <FormError text={error} />
      <Button type="submit" variant="primary" disabled={!ready}>
        Войти
      </Button>
    </form>
  );
};

/** Первый админ пустой aga: логин и пароль, заданные здесь, — его учётка.
 *  Пароль — дважды: опечатку исправить некому, другого админа ещё нет. */
const FirstAdminForm = ({ onTaken }: { onTaken: () => void }) => {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [repeat, setRepeat] = useState('');
  const { error, setError, busy, submit } = useSubmit();
  const ready = Boolean(username.trim() && password && repeat) && !busy;

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!ready) return;
    if (/\s/.test(username.trim())) return setError('Логин — одним словом, без пробелов');
    if (password !== repeat) return setError('Пароли не совпадают');
    void submit(
      () => me.createFirstAdmin(username.trim(), password),
      (e) => {
        // Пока форма была открыта, админа создал кто-то другой.
        if (!me.needs_admin) onTaken();
        return isAxiosError(e) && e.response?.status === 409
          ? 'Это имя уже занято'
          : 'Не удалось создать админа';
      },
    );
  };

  return (
    <form onSubmit={onSubmit} className="flex w-72 flex-col gap-2">
      <Field label="Логин" autoComplete="username" value={username} onChange={setUsername} autoFocus />
      <Field
        label="Пароль"
        type="password"
        autoComplete="new-password"
        value={password}
        onChange={setPassword}
      />
      <Field
        label="Пароль ещё раз"
        type="password"
        autoComplete="new-password"
        value={repeat}
        onChange={setRepeat}
      />
      <FormError text={error} />
      <Button type="submit" variant="primary" disabled={!ready}>
        Создать админа
      </Button>
    </form>
  );
};

// Своя страница входа веб-клиента: логин/пароль локальной учётки из БД;
// кнопка SSO показывается, если в ядре включён опциональный Keycloak. В пустой
// aga войти не под кем — вместо входа создают первого админа.
const LoginPage = observer(() => {
  const [adminTaken, setAdminTaken] = useState(false);

  return (
    <div className="flex h-dvh flex-col items-center justify-center gap-4 bg-muted/40">
      <div className="text-3xl font-semibold text-foreground">aga</div>
      {me.needs_admin ? (
        <>
          <div className="w-72 text-center text-muted-foreground">
            Здесь ещё никого нет. Создайте админа — он заведёт остальных.
          </div>
          <FirstAdminForm onTaken={() => setAdminTaken(true)} />
        </>
      ) : (
        <>
          <div className="w-72 text-center text-muted-foreground">
            {adminTaken
              ? 'Админа уже создали. Войдите или попросите завести вам учётку.'
              : 'Доступ только для участников'}
          </div>
          {me.local_enabled && <SignInForm />}
          {me.sso_enabled && (
            <Link href={me.loginUrl}>
              <Button variant={me.local_enabled ? 'outline' : 'primary'}>Войти через SSO</Button>
            </Link>
          )}
        </>
      )}
    </div>
  );
});

export default LoginPage;
