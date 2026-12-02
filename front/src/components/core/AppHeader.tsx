import { observer } from 'mobx-react-lite';
import { NavLink, useLocation } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';
import me from '@/services/me';
import { useApp } from '@/store-hooks';
import { SelectInput } from '@/components/core/inputs';
import { LanguageSwitcher } from '@/components/ui/LanguageSwitcher';

export type TabName =
  | 'workstations'
  | 'sessions'
  | 'files'
  | 'chat'
  | 'config';

export const AppHeader = observer(() => {
  const { t } = useTranslation();
  const { activeProject } = useApp();
  const location = useLocation();
  const configOpen = location.pathname.startsWith('/config');

  const TABS: Array<{ tab: TabName; label: string; to: string }> = [
    { tab: 'workstations', label: t('navigation.workstations'), to: '/workstations' },
    { tab: 'sessions', label: t('navigation.sessions'), to: '/sessions' },
    { tab: 'files', label: t('navigation.files'), to: '/files' },
    { tab: 'chat', label: t('navigation.chat'), to: '/chat' },
    { tab: 'config', label: t('navigation.config'), to: '/config/env' },
  ];

  // Второе топ-меню: появляется, когда открыт Config.
  const CONFIG_MENU: Array<{ tab: string; label: string; to: string }> = [
    { tab: 'projects', label: t('navigation.projects'), to: '/config/projects' },
    { tab: 'env', label: t('navigation.env'), to: '/config/env' },
    { tab: 'users', label: t('navigation.users'), to: '/config/users' },
    { tab: 'skills', label: t('navigation.skills'), to: '/config/skills' },
    { tab: 'shortcuts', label: t('navigation.shortcuts'), to: '/config/shortcuts' },
    { tab: 'agent-sets', label: t('navigation.agentSets'), to: '/config/agent-sets' },
    { tab: 'llms', label: t('navigation.llms'), to: '/config/llms' },
    { tab: 'mcp', label: t('navigation.mcp'), to: '/config/mcp' },
    { tab: 'help', label: t('navigation.help'), to: '/config/help' },
  ];

  const navItemClass = ({ isActive }: { isActive: boolean }) =>
    cn(
      'cursor-pointer rounded-md px-3 py-1.5 text-sm font-medium transition-colors',
      isActive
        ? 'bg-muted text-foreground'
        : 'text-muted-foreground hover:text-foreground',
    );

  return (
    <header className="border-b border-border bg-background">
      <div className="flex items-center gap-4 px-5 py-2.5">
        <span className="font-semibold text-foreground">aga</span>
        <SelectInput
          input={activeProject}
          optionKey={(p) => String(p.id)}
          optionLabel={(p) => p.git_url}
          emptyLabel={t('navigation.allProjects')}
          className="h-8"
        />
        <nav className="flex gap-1">
          {TABS.map(({ tab: t2, label, to }) => (
            <NavLink
              key={t2}
              to={{ pathname: to, search: location.search }}
              className={({ isActive }) =>
                cn(
                  'cursor-pointer rounded-md px-3 py-1.5 text-sm font-medium transition-colors',
                  (t2 === 'config' ? configOpen : isActive)
                    ? 'bg-muted text-foreground'
                    : 'text-muted-foreground hover:text-foreground',
                )
              }
            >
              {label}
            </NavLink>
          ))}
        </nav>
        <span className="flex-1" />
        <LanguageSwitcher />
        {me.user && !me.anonymous && (
          <NavLink
            to={{ pathname: '/profile', search: location.search }}
            className="flex items-center gap-2 text-sm font-medium text-foreground transition-colors hover:text-foreground/80"
            title={t('navigation.profile')}
          >
            <span>{me.user.name}</span>
            {me.user.is_super_user && <Badge variant="warn">admin</Badge>}
          </NavLink>
        )}
      </div>
      {configOpen && (
        <nav className="flex gap-1 border-t border-border bg-muted/40 px-5 py-1.5">
          {CONFIG_MENU.map(({ tab: t2, label, to }) => (
            <NavLink
              key={t2}
              to={{ pathname: to, search: location.search }}
              className={navItemClass}
            >
              {label}
            </NavLink>
          ))}
        </nav>
      )}
    </header>
  );
});