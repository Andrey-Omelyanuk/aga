import { observer } from 'mobx-react-lite';
import { MessageSquare, PanelLeftClose, PanelLeftOpen, Plus, Settings, ShieldCheck } from 'lucide-react';
import { useState } from 'react';
import { NavLink, useLocation, useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Select } from '@/components/ui/select';
import { ChatList } from '@/components/chat/ChatList';
import { UserName } from '@/components/core/UserName';
import { cn } from '@/lib/utils';
import { SettingsMenu } from './SettingsMenu';
import { useProjectChats } from './useProjectChats';
import me from '@/services/me';
import { settingsHome } from '@/utils/settingsHome';
import { useIsMobile } from '@/utils/useMediaQuery';

const COLLAPSE_KEY = 'aga_sidebar_collapsed';

export interface AppSidebarProps {
  /** Проекты загружены, и их нет: на месте чатов — стартовый экран. */
  noProjects?: boolean;
}

export const AppSidebar = observer(({ noProjects = false }: AppSidebarProps) => {
  const { t } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const [collapsedChoice, setCollapsed] = useState(
    () => localStorage.getItem(COLLAPSE_KEY) === '1',
  );
  const isMobile = useIsMobile();

  const toggleCollapsed = () => {
    setCollapsed((prev) => {
      const next = !prev;
      localStorage.setItem(COLLAPSE_KEY, next ? '1' : '0');
      return next;
    });
  };

  const chatMode = /^\/chat(\/|$)/.test(location.pathname);
  // Телефон: список чатов — на весь экран (открытый чат его закрывает), а меню
  // настроек — узкой полосой значков рядом со страницей. Без проектов списка
  // чатов нет — место отдано стартовому экрану.
  const chatListMode = chatMode && !noProjects;
  const collapsed = isMobile ? !chatListMode : collapsedChoice;
  const {
    chats,
    currentChatId,
    activeProject,
    hasProjects,
    frozen,
    canCreate,
    createChat,
    createPrivateChat,
  } = useProjectChats(chatMode);
  // Переходы сохраняют проект в адресе (`?project=`).
  const go = (pathname: string) => navigate({ pathname, search: location.search });
  const toggleMode = () => go(chatMode ? settingsHome() : '/chat');

  const user = me.user;
  const initial = user?.name?.slice(0, 1).toUpperCase() ?? '?';

  return (
    <aside
      data-testid="sidebar"
      className={cn(
        'flex shrink-0 flex-col border-r border-border bg-background transition-[width] duration-150',
        collapsed ? 'w-14' : 'w-full md:w-64',
        chatListMode && currentChatId !== null && 'hidden md:flex',
      )}
    >
      {/* Сверху: в чатах — выбор проекта слева и кнопка сворачивания справа,
          в настройках — кнопка сворачивания справа. */}
      <div className={cn('flex items-center gap-1.5 border-b border-border p-2', collapsed && 'justify-center')}>
        {chatListMode && !collapsed && (
          <Select
            className="min-w-0 flex-1 text-muted-foreground"
            value={String(activeProject.value ?? '')}
            onChange={(e) => {
              if (e.target.value) activeProject.setFromString(e.target.value);
              else activeProject.set(undefined);
            }}
            disabled={!hasProjects}
          >
            <option value="">{t('chat.selectProject')}</option>
            {activeProject.options.items.map((p) => (
              <option key={p.id} value={String(p.id)}>
                {p.name}
              </option>
            ))}
          </Select>
        )}
        {!chatListMode && !collapsed && (
          <>
            <span className="px-2 text-base font-semibold tracking-tight text-foreground">aga</span>
            <span className="flex-1" />
          </>
        )}
        <Button
          variant="ghost"
          size="icon"
          className="hidden shrink-0 md:inline-flex"
          data-testid="sidebar-toggle"
          aria-label={collapsed ? t('navigation.expandSidebar') : t('navigation.collapseSidebar')}
          title={collapsed ? t('navigation.expandSidebar') : t('navigation.collapseSidebar')}
          onClick={toggleCollapsed}
        >
          {collapsed ? <PanelLeftOpen className="h-4 w-4" /> : <PanelLeftClose className="h-4 w-4" />}
        </Button>
      </div>

      {chatListMode && (
        <div className={cn('flex gap-1.5 p-2 pb-0', collapsed && 'flex-col items-center')}>
          <Button
            variant="outline"
            className={collapsed ? undefined : 'min-w-0 flex-1'}
            size={collapsed ? 'icon' : 'default'}
            aria-label={t('chat.newChat')}
            title={frozen ? t('sessions.projectFrozen') : t('chat.newChat')}
            onClick={() => void createChat()}
            disabled={!canCreate}
          >
            {collapsed ? <Plus className="h-4 w-4" /> : t('chat.newChat')}
          </Button>
          {me.is_admin && (
            <Button
              variant="outline"
              size="icon"
              className="shrink-0"
              aria-label={t('chat.newPrivateChat')}
              title={t('chat.newPrivateChat')}
              onClick={() => void createPrivateChat()}
            >
              <ShieldCheck className="h-4 w-4" />
            </Button>
          )}
        </div>
      )}
      {chatMode ? (
        <ChatList
          chats={chats}
          currentId={currentChatId}
          onSelect={(cid) => go(`/chat/${cid}`)}
          compact={collapsed}
        />
      ) : (
        <SettingsMenu collapsed={collapsed} isAdmin={me.is_admin} />
      )}

      {/* Низ сайдбара: аватар и имя — переход в профиль; шестерёнка — режим настроек / обратно к чатам. */}
      <div className="mt-auto border-t border-border p-2.5">
        <div
          className={cn(
            'flex',
            collapsed ? 'flex-col items-center gap-2' : 'items-center gap-2',
          )}
        >
        {user && !me.anonymous ? (
          <NavLink
            to={{ pathname: '/profile', search: location.search }}
            title={t('navigation.profile')}
            className={cn(
              'flex min-w-0 items-center gap-2 rounded-md p-1 transition-colors hover:bg-muted/50',
              collapsed ? 'justify-center' : 'flex-1',
            )}
          >
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-muted text-xs font-semibold uppercase text-muted-foreground">
              {initial}
            </span>
            {!collapsed && (
              <span className="min-w-0 flex-1">
                <span className="flex items-center gap-1">
                  <UserName
                    className="truncate text-sm font-medium text-foreground"
                    name={user.name}
                    kind={user.kind}
                  />
                  {user.is_super_user && <Badge variant="warn">admin</Badge>}
                </span>
              </span>
            )}
          </NavLink>
        ) : (
          <span className={collapsed ? undefined : 'flex-1'} />
        )}
        <Button
          variant="ghost"
          size="icon"
          aria-label={chatMode ? t('navigation.settings') : t('navigation.chats')}
          title={chatMode ? t('navigation.settings') : t('navigation.chats')}
          onClick={toggleMode}
          className={cn('shrink-0', !chatMode && 'bg-muted text-foreground')}
        >
          {chatMode ? <Settings className="h-4 w-4" /> : <MessageSquare className="h-4 w-4" />}
        </Button>
        </div>
      </div>
    </aside>
  );
});
