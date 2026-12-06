import { observer } from 'mobx-react-lite';
import { useEffect, useRef } from 'react';
import { NavLink, useLocation } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { UserName } from '@/components/core/UserName';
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
    { tab: 'teams', label: t('navigation.teams'), to: '/config/teams' },
    { tab: 'agents', label: t('navigation.agents'), to: '/config/agents' },
    { tab: 'llms', label: t('navigation.llms'), to: '/config/llms' },
    { tab: 'mcp', label: t('navigation.mcp'), to: '/config/mcp' },
    { tab: 'help', label: t('navigation.help'), to: '/config/help' },
  ];

  // Пункт меню: на узком экране меню — прокручиваемая полоса, пункты не сжимаются.
  const itemClass = (active: boolean) =>
    cn(
      'shrink-0 cursor-pointer whitespace-nowrap rounded-md px-2.5 py-1.5 text-sm font-medium transition-colors sm:px-3',
      active ? 'bg-muted text-foreground' : 'text-muted-foreground hover:text-foreground',
    );

  // Меню на узком экране прокручивается — активный пункт держим на виду.
  const navRef = useRef<HTMLElement>(null);
  const subNavRef = useRef<HTMLElement>(null);
  useEffect(() => {
    for (const nav of [navRef.current, subNavRef.current]) {
      const active = nav?.querySelector<HTMLElement>('[aria-current="page"], [data-active="true"]');
      active?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    }
  }, [location.pathname]);

  return (
    <header className="border-b border-border bg-background">
      {/* lg+: одна строка. Уже: логотип, проект, язык и юзер — первой строкой,
          меню — второй, прокручиваемой полосой. */}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 px-3 py-2 sm:px-5 lg:flex-nowrap lg:gap-x-4 lg:py-2.5">
        <span className="font-semibold text-foreground">aga</span>
        <div className="min-w-0 flex-1 lg:flex-none">
          <SelectInput
            input={activeProject}
            optionKey={(p) => String(p.id)}
            optionLabel={(p) => p.git_url}
            emptyLabel={t('navigation.allProjects')}
            className="h-8 w-full min-w-0 lg:w-60 xl:w-72"
          />
        </div>
        <nav
          ref={navRef}
          className="no-scrollbar order-last flex w-full gap-1 overflow-x-auto lg:order-none lg:w-auto"
        >
          {TABS.map(({ tab: t2, label, to }) => (
            <NavLink
              key={t2}
              to={{ pathname: to, search: location.search }}
              data-active={t2 === 'config' && configOpen ? 'true' : undefined}
              className={({ isActive }) => itemClass(t2 === 'config' ? configOpen : isActive)}
            >
              {label}
            </NavLink>
          ))}
        </nav>
        <span className="hidden flex-1 lg:block" />
        <LanguageSwitcher />
        {me.user && !me.anonymous && (
          <NavLink
            to={{ pathname: '/profile', search: location.search }}
            className="flex min-w-0 items-center gap-2 text-sm font-medium text-foreground transition-colors hover:text-foreground/80"
            title={t('navigation.profile')}
          >
            <UserName className="max-w-[6rem] truncate sm:max-w-none" name={me.user.name} kind={me.user.kind} />
            {me.user.is_super_user && <Badge variant="warn">admin</Badge>}
          </NavLink>
        )}
      </div>
      {configOpen && (
        <nav
          ref={subNavRef}
          className="no-scrollbar flex gap-1 overflow-x-auto border-t border-border bg-muted/40 px-3 py-1.5 sm:px-5"
        >
          {CONFIG_MENU.map(({ tab: t2, label, to }) => (
            <NavLink
              key={t2}
              to={{ pathname: to, search: location.search }}
              className={({ isActive }) => itemClass(isActive)}
            >
              {label}
            </NavLink>
          ))}
        </nav>
      )}
    </header>
  );
});