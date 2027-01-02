import {
  ChevronRight,
  CircleQuestionMark,
  Cpu,
  Folder,
  Keyboard,
  ListChecks,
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
import { Fold } from './Fold';

const SPACES = { to: '/spaces', label: 'navigation.spaces', Icon: PanelsTopLeft };
const ITEMS = [
  { to: '/config/projects', label: 'navigation.projects', Icon: Folder },
  { to: '/plans', label: 'navigation.plans', Icon: ListChecks },
  { to: '/config/users', label: 'navigation.users', Icon: Users },
  { to: '/config/teams', label: 'navigation.teams', Icon: UsersRound },
  { to: '/config/skills', label: 'navigation.skills', Icon: Sparkle },
  { to: '/config/shortcuts', label: 'navigation.shortcuts', Icon: Keyboard },
  { to: '/config/llms', label: 'navigation.llms', Icon: Cpu },
  { to: '/config/mcp', label: 'navigation.mcp', Icon: Plug },
  { to: '/profile', label: 'navigation.profile', Icon: User },
  { to: '/config/help', label: 'navigation.help', Icon: CircleQuestionMark },
];

export interface SettingsMenuProps {
  collapsed: boolean;
  /** Админу Spaces — первым пунктом, участнику — в «Технических деталях». */
  isAdmin: boolean;
}

/** Разделы настроек; в свёрнутом сайдбаре — одни значки. */
export const SettingsMenu = ({ collapsed, isAdmin }: SettingsMenuProps) => {
  const { t } = useTranslation();
  const { pathname, search } = useLocation();
  // Человек на странице станции или её файлов — его раздел меню раскрыт.
  const onStation = /^\/(spaces|workstations|files)(\/|$)/.test(pathname);
  const row = cn(
    'flex items-center rounded-md text-sm font-medium transition-colors',
    collapsed ? 'justify-center px-2 py-2' : 'gap-2.5 px-3 py-2',
  );
  const idle = 'text-muted-foreground hover:bg-muted/50 hover:text-foreground';
  const link = ({ to, label, Icon }: (typeof ITEMS)[number]) => (
    <NavLink
      key={to}
      to={{ pathname: to, search }}
      title={collapsed ? t(label) : undefined}
      className={({ isActive }) => cn(row, isActive ? 'bg-muted text-foreground' : idle)}
    >
      <Icon className="h-4 w-4 shrink-0" />
      {!collapsed && <span>{t(label)}</span>}
    </NavLink>
  );
  return (
    <nav className="flex-1 overflow-y-auto p-2">
      {isAdmin && link(SPACES)}
      {ITEMS.map(link)}
      {!isAdmin && (
        <Fold
          name="tech-menu"
          data-testid="tech-details"
          openByDefault={onStation}
          className="group/tech mt-2 border-t border-border pt-2"
        >
          <summary
            title={collapsed ? t('common.techDetails') : undefined}
            className={cn(row, idle, 'cursor-pointer')}
          >
            <ChevronRight className="h-4 w-4 shrink-0 transition-transform group-open/tech:rotate-90" />
            {!collapsed && <span>{t('common.techDetails')}</span>}
          </summary>
          {link(SPACES)}
        </Fold>
      )}
    </nav>
  );
};
