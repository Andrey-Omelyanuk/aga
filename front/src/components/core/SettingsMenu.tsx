import {
  CircleQuestionMark,
  Cpu,
  Folder,
  Keyboard,
  PanelsTopLeft,
  Plug,
  Sparkle,
  User,
  Users,
  UsersRound,
} from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { NavLink, useLocation } from 'react-router-dom';
import { cn } from '@/lib/utils';

const ITEMS = [
  { to: '/spaces', label: 'navigation.spaces', Icon: PanelsTopLeft },
  { to: '/config/projects', label: 'navigation.projects', Icon: Folder },
  { to: '/config/users', label: 'navigation.users', Icon: Users },
  { to: '/config/teams', label: 'navigation.teams', Icon: UsersRound },
  { to: '/config/skills', label: 'navigation.skills', Icon: Sparkle },
  { to: '/config/shortcuts', label: 'navigation.shortcuts', Icon: Keyboard },
  { to: '/config/llms', label: 'navigation.llms', Icon: Cpu },
  { to: '/config/mcp', label: 'navigation.mcp', Icon: Plug },
  { to: '/profile', label: 'navigation.profile', Icon: User },
  { to: '/config/help', label: 'navigation.help', Icon: CircleQuestionMark },
];

/** Разделы настроек; в свёрнутом сайдбаре — одни значки. */
export const SettingsMenu = ({ collapsed }: { collapsed: boolean }) => {
  const { t } = useTranslation();
  const { search } = useLocation();
  return (
    <nav className="flex-1 overflow-y-auto p-2">
      {ITEMS.map(({ to, label, Icon }) => (
        <NavLink
          key={to}
          to={{ pathname: to, search }}
          title={collapsed ? t(label) : undefined}
          className={({ isActive }) =>
            cn(
              'flex items-center rounded-md text-sm font-medium transition-colors',
              collapsed ? 'justify-center px-2 py-2' : 'gap-2.5 px-3 py-2',
              isActive
                ? 'bg-muted text-foreground'
                : 'text-muted-foreground hover:bg-muted/50 hover:text-foreground',
            )
          }
        >
          <Icon className="h-4 w-4 shrink-0" />
          {!collapsed && <span>{t(label)}</span>}
        </NavLink>
      ))}
    </nav>
  );
};
