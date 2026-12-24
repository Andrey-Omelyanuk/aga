import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { CoreFiles } from '@/components/files/CoreFiles';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardMeta, CardTitle } from '@/components/ui/card';
import { LanguageSwitcher } from '@/components/ui/LanguageSwitcher';
import me from '@/services/me';
import { theme, type ThemeChoice } from '@/utils/theme';

const ThemeSwitcher = observer(() => {
  const { t } = useTranslation();
  const options: Array<{ value: ThemeChoice; label: string }> = [
    { value: 'light', label: t('profile.themeLight') },
    { value: 'dark', label: t('profile.themeDark') },
    { value: 'system', label: t('profile.themeSystem') },
  ];
  return (
    <div className="flex flex-wrap gap-1" data-testid="theme-switcher">
      {options.map(({ value, label }) => (
        <Button
          key={value}
          size="sm"
          variant={theme.choice === value ? 'primary' : 'ghost'}
          aria-pressed={theme.choice === value}
          onClick={() => theme.set(value)}
        >
          {label}
        </Button>
      ))}
    </div>
  );
});

const ProfilePage = observer(() => {
  const { t } = useTranslation();
  const user = me.user;

  return (
    <div className="max-w-xl">
      <Card>
        <CardTitle>
          {user?.name} <Badge variant="info">{user?.kind}</Badge>
          {user?.is_super_user && <Badge variant="warn">admin</Badge>}
        </CardTitle>
        <CardMeta>#{user?.id}</CardMeta>
        <div className="mt-3">
          <Button variant="outline" size="sm" onClick={me.logout}>
            {t('profile.logout')}
          </Button>
        </div>
      </Card>
      <Card>
        <CardTitle>{t('profile.language')}</CardTitle>
        <div className="mt-2">
          <LanguageSwitcher />
        </div>
      </Card>
      <Card>
        <CardTitle>{t('profile.theme')}</CardTitle>
        <div className="mt-2">
          <ThemeSwitcher />
        </div>
      </Card>
      {user && (
        <Card>
          <CardTitle>{t('files.myFiles')}</CardTitle>
          <CardMeta>{t('files.myFilesNote')}</CardMeta>
          <div className="mt-2">
            <CoreFiles area="user" owner={user.id} canWrite />
          </div>
        </Card>
      )}
    </div>
  );
});

export default ProfilePage;
