import { observer } from 'mobx-react-lite';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { EmptyState } from '@/components/ui/tabs';
import { Page } from '@/components/core/Page';
import { UserName } from '@/components/core/UserName';
import { User } from '@/models/core';
import { userApi } from '@/models/project';
import me from '@/services/me';
import { toaster } from '@/utils/toaster';
import { useQuery } from '@/utils/mobx';

export interface UserListProps {
  users: User[];
  /** Глобальный админ: заводит ботов, активирует и деактивирует пользователей. */
  isAdmin: boolean;
  onChanged: () => void;
}

/** Пользователи aga: люди из SSO и боты (значок у имени). Админ заводит
 *  бота — пользователя без входа — и активирует/деактивирует любого:
 *  деактивированный входит и читает, но никуда не пишет, и его агент молчит. */
export const UserList = observer(({ users, isAdmin, onChanged }: UserListProps) => {
  const { t } = useTranslation();
  const [botName, setBotName] = useState('');

  const createBot = async () => {
    const name = botName.trim();
    if (!name) return;
    try {
      await userApi.createBot(name);
      toaster.show({ message: t('users.botCreated'), intent: 'success' });
      setBotName('');
      onChanged();
    } catch {
      toaster.show({ message: t('users.botCreateError'), intent: 'danger' });
    }
  };

  const setActive = async (user: User, active: boolean) => {
    try {
      await userApi.setActive(user.id, active);
      onChanged();
    } catch {
      toaster.show({ message: t('users.activeError'), intent: 'danger' });
    }
  };

  return (
    <div>
      {isAdmin && (
        <div className="mb-4 flex items-center gap-2">
          <Input
            placeholder={t('users.newBotName')}
            aria-label={t('users.newBotName')}
            value={botName}
            onChange={(e) => setBotName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void createBot();
            }}
          />
          <Button onClick={createBot} disabled={!botName.trim()}>
            {t('users.createBot')}
          </Button>
        </div>
      )}
      {users.length === 0 && <EmptyState>{t('config.personnelEmpty')}</EmptyState>}
      {users.map((u) => (
        <Card key={u.id} data-testid="user">
          <CardTitle>
            <UserName name={u.name} kind={u.kind} />{' '}
            {u.is_super_user && <Badge variant="warn">{t('users.admin')}</Badge>}{' '}
            {!u.active && <Badge variant="warn">{t('users.inactive')}</Badge>}
          </CardTitle>
          <CardMeta>
            #{u.id} · {t(u.isBot ? 'users.kindBot' : 'users.kindHuman')}
          </CardMeta>
          {isAdmin && (
            <div className="mt-2">
              <Button variant="outline" size="sm" onClick={() => void setActive(u, !u.active)}>
                {t(u.active ? 'users.deactivate' : 'users.activate')}
              </Button>
            </div>
          )}
        </Card>
      ))}
    </div>
  );
});

export const PersonnelPanel = observer(() => {
  const [users] = useQuery(User, { autoupdate: true });
  return (
    <Page queries={[users]}>
      <UserList users={users.items} isAdmin={me.is_admin} onChanged={() => users.shadowLoad()} />
    </Page>
  );
});
