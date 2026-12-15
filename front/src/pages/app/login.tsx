import { useState, type FormEvent } from 'react';
import { observer } from 'mobx-react-lite';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Link } from '@/components/ui/link';
import me from '@/services/me';

// Своя страница входа веб-клиента: логин/пароль локальной учётки из БД;
// кнопка SSO показывается, если в ядре включён опциональный Keycloak.
const LoginPage = observer(() => {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!username.trim() || !password || busy) return;
    setBusy(true);
    setError(null);
    try {
      await me.loginLocal(username.trim(), password);
    } catch {
      setError('Неверный логин или пароль');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex h-dvh flex-col items-center justify-center gap-4 bg-muted/40">
      <div className="text-3xl font-semibold text-foreground">aga</div>
      <div className="text-muted-foreground">Доступ только для участников</div>
      {me.local_enabled && (
        <form onSubmit={(e) => void submit(e)} className="flex w-72 flex-col gap-2">
          <Input
            type="text"
            placeholder="Логин"
            aria-label="Логин"
            autoComplete="username"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            autoFocus
          />
          <Input
            type="password"
            placeholder="Пароль"
            aria-label="Пароль"
            autoComplete="current-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
          {error && <div role="alert" className="text-sm text-destructive">{error}</div>}
          <Button type="submit" variant="primary" disabled={busy || !username.trim() || !password}>
            Войти
          </Button>
        </form>
      )}
      {me.sso_enabled && (
        <Link href={me.loginUrl}>
          <Button variant={me.local_enabled ? 'outline' : 'primary'}>Войти через SSO</Button>
        </Link>
      )}
    </div>
  );
});

export default LoginPage;
