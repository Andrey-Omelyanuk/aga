import { observer } from 'mobx-react-lite';
import { useEffect, useState } from 'react';
import { NavLink, useLocation, useNavigate } from 'react-router-dom';
import { useTranslation } from 'react-i18next';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ChatList } from '@/components/chat/ChatList';
import { SelectInput } from '@/components/core/inputs';
import { UserName } from '@/components/core/UserName';
import { cn } from '@/lib/utils';
import me from '@/services/me';
import pub_sub from '@/services/pub-sub';
import { useApp } from '@/store-hooks';
import { Chat, openSession } from '@/models/chat';
import { useQuery } from '@/utils/mobx';
import { throttle } from '@/utils/throttle';
import { useIsMobile } from '@/utils/useMediaQuery';
import { toaster } from '@/utils/toaster';

const COLLAPSE_KEY = 'aga_sidebar_collapsed';

type IconName =
  | 'spaces'
  | 'projects'
  | 'users'
  | 'teams'
  | 'skills'
  | 'shortcuts'
  | 'llms'
  | 'profile';

function MenuIcon({ name }: { name: IconName }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4 shrink-0"
    >
      {name === 'spaces' && (
        <>
          <rect x="3" y="3" width="18" height="18" rx="2" />
          <path d="M3 9h18" />
          <path d="M9 21V9" />
        </>
      )}
      {name === 'projects' && (
        <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
      )}
      {name === 'users' && (
        <>
          <path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" />
          <circle cx="9" cy="7" r="4" />
          <path d="M22 21v-2a4 4 0 0 0-3-3.87" />
          <path d="M16 3.13a4 4 0 0 1 0 7.75" />
        </>
      )}
      {name === 'teams' && (
        <>
          <circle cx="12" cy="7" r="3.5" />
          <path d="M5 21v-1a7 7 0 0 1 14 0v1" />
          <path d="M19 3.13a4 4 0 0 1 0 7.75" />
        </>
      )}
      {name === 'skills' && (
        <path d="M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2z" />
      )}
      {name === 'shortcuts' && (
        <>
          <rect x="2" y="5" width="20" height="14" rx="2" />
          <path d="M6 9h.01M10 9h.01M14 9h.01M18 9h.01M6 13h.01M18 13h.01M10 13h4" />
        </>
      )}
      {name === 'llms' && (
        <>
          <rect x="6" y="6" width="12" height="12" rx="2" />
          <path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4" />
        </>
      )}
      {name === 'profile' && (
        <>
          <circle cx="12" cy="8" r="4" />
          <path d="M4 21a8 8 0 0 1 16 0" />
        </>
      )}
    </svg>
  );
}

/** Шестерёнка — переход из чатов в настройки. */
function GearIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </svg>
  );
}

/** Облачко чата — возврат из настроек в чаты. */
function ChatIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
    </svg>
  );
}

function PlusIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

function CollapseIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <rect x="3" y="3" width="18" height="18" rx="2" />
      <path d="M9 3v18" />
      <path d="m15 9-3 3 3 3" />
    </svg>
  );
}

function ExpandIcon() {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="h-4 w-4"
    >
      <rect x="3" y="3" width="18" height="18" rx="2" />
      <path d="M9 3v18" />
      <path d="m12 9 3 3-3 3" />
    </svg>
  );
}

export const AppSidebar = observer(() => {
  const { t } = useTranslation();
  const { activeProject } = useApp();
  const location = useLocation();
  const navigate = useNavigate();
  const [chats] = useQuery(Chat, { autoupdate: true });
  const [creating, setCreating] = useState(false);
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

  // Список чатов обновляется по websocket: новое сообщение (в том числе из
  // другого процесса-агента) перезагружает список без опроса.
  useEffect(() => {
    const reload = throttle(() => void chats.load(), 1000);
    const unsubscribe = pub_sub.on_message(() => reload());
    return () => {
      reload.cancel();
      unsubscribe();
    };
  }, [chats]);

  const chatMode = /^\/chat(\/|$)/.test(location.pathname);
  // Телефон: список чатов — на весь экран (открытый чат его закрывает), а меню
  // настроек — узкой полосой значков рядом со страницей.
  const collapsed = isMobile ? !chatMode : collapsedChoice;
  const projects = activeProject.options.items;
  const hasProjects = projects.length > 0;

  // Проект в режиме чатов всегда выбран: если в URL его нет — берём первый.
  useEffect(() => {
    if (!chatMode || !hasProjects) return;
    if (activeProject.value === undefined || activeProject.value === null) {
      activeProject.set(projects[0].id);
    }
  }, [chatMode, hasProjects, activeProject.value, projects, activeProject]);

  const selectedProjectId =
    activeProject.value !== undefined && activeProject.value !== null
      ? Number(activeProject.value)
      : null;
  const selectedProject = projects.find((p) => p.id === selectedProjectId);
  const chatMatch = location.pathname.match(/^\/chat\/(\d+)/);
  const currentChatId = chatMatch ? Number(chatMatch[1]) : null;
  const visibleChats =
    selectedProjectId === null
      ? chats.items
      : // Общие чаты (без проекта) видны при любом выбранном проекте.
        chats.items.filter((c) => c.project_id === selectedProjectId || !c.project_id);

  // Ушли из чата — его отметка «прочитано» уже в ядре: перечитать список.
  useEffect(() => {
    if (currentChatId !== null) return () => void chats.load();
  }, [chats, currentChatId]);

  // Открыт чат другого проекта (ссылка, закладка) — показать список его
  // проекта. Дальше выбор за человеком: сменил проект — чат остаётся открытым.
  const openChatProject = chats.items.find((c) => c.id === currentChatId)?.project_id || null;
  useEffect(() => {
    if (openChatProject === null || !hasProjects) return;
    if (Number(activeProject.value) !== openChatProject) activeProject.set(openChatProject);
  }, [currentChatId, openChatProject, hasProjects, activeProject]);

  // Проект живёт в адресе (`?project=`): переходы его сохраняют.
  const go = (pathname: string) => navigate({ pathname, search: location.search });

  const createChat = async () => {
    if (!selectedProject || selectedProject.frozen || creating) return;
    setCreating(true);
    try {
      const chat = await openSession(selectedProject.id);
      void chats.load();
      go(`/chat/${chat.id}`);
    } catch {
      toaster.show({ message: t('sessions.failedToOpen'), intent: 'danger' });
    } finally {
      setCreating(false);
    }
  };

  const chatUnavailable = !chatMode && !hasProjects;

  const toggleMode = () => {
    if (chatMode) {
      go('/spaces');
    } else if (hasProjects) {
      go('/chat');
    }
  };

  const SETTINGS_ITEMS: Array<{ key: IconName; label: string; to: string }> = [
    { key: 'spaces', label: t('navigation.spaces'), to: '/spaces' },
    { key: 'projects', label: t('navigation.projects'), to: '/config/projects' },
    { key: 'users', label: t('navigation.users'), to: '/config/users' },
    { key: 'teams', label: t('navigation.teams'), to: '/config/teams' },
    { key: 'skills', label: t('navigation.skills'), to: '/config/skills' },
    { key: 'shortcuts', label: t('navigation.shortcuts'), to: '/config/shortcuts' },
    { key: 'llms', label: t('navigation.llms'), to: '/config/llms' },
    { key: 'profile', label: t('navigation.profile'), to: '/profile' },
  ];

  const itemClass = (active: boolean) =>
    cn(
      'flex items-center rounded-md text-sm font-medium transition-colors',
      collapsed ? 'justify-center px-2 py-2' : 'gap-2.5 px-3 py-2',
      active
        ? 'bg-muted text-foreground'
        : 'text-muted-foreground hover:bg-muted/50 hover:text-foreground',
    );

  const user = me.user;
  const initial = user?.name?.slice(0, 1).toUpperCase() ?? '?';

  return (
    <aside
      data-testid="sidebar"
      className={cn(
        'flex shrink-0 flex-col border-r border-border bg-background transition-[width] duration-150',
        collapsed ? 'w-14' : 'w-full md:w-64',
        chatMode && currentChatId !== null && 'hidden md:flex',
      )}
    >
      {/* Сверху: в чатах — выбор проекта слева и кнопка сворачивания справа,
          в настройках — кнопка сворачивания справа. */}
      <div className={cn('flex items-center gap-1.5 border-b border-border p-2', collapsed && 'justify-center')}>
        {chatMode && !collapsed && (
          <div className="min-w-0 flex-1">
            <SelectInput
              input={activeProject}
              optionKey={(p) => String(p.id)}
              optionLabel={(p) => p.name}
              emptyLabel={t('chat.selectProject')}
              disabled={!hasProjects}
              className="w-full min-w-0"
            />
          </div>
        )}
        {!chatMode && !collapsed && (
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
          {collapsed ? <ExpandIcon /> : <CollapseIcon />}
        </Button>
      </div>

      {chatMode && (
        <div className={cn('p-2 pb-0', collapsed && 'flex justify-center')}>
          <Button
            variant="outline"
            className={collapsed ? undefined : 'w-full'}
            size={collapsed ? 'icon' : 'default'}
            aria-label={t('chat.newChat')}
            title={selectedProject?.frozen ? t('sessions.projectFrozen') : t('chat.newChat')}
            onClick={() => void createChat()}
            disabled={!selectedProject || selectedProject.frozen || creating}
          >
            {collapsed ? <PlusIcon /> : t('chat.newChat')}
          </Button>
        </div>
      )}
      {chatMode ? (
        <ChatList
          chats={visibleChats}
          currentId={currentChatId}
          onSelect={(cid) => go(`/chat/${cid}`)}
          compact={collapsed}
        />
      ) : (
        <nav className="flex-1 overflow-y-auto p-2">
          {SETTINGS_ITEMS.map(({ key, label, to }) => (
            <NavLink
              key={key}
              to={{ pathname: to, search: location.search }}
              title={collapsed ? label : undefined}
              className={({ isActive }) => itemClass(isActive)}
            >
              <MenuIcon name={key} />
              {!collapsed && <span>{label}</span>}
            </NavLink>
          ))}
        </nav>
      )}

      {/* Низ сайдбара: аватар и имя — переход в профиль; шестерёнка — режим настроек / обратно к чатам
          (если проекта ещё нет, режим чатов недоступен). */}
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
        <div className="group relative shrink-0">
          <Button
            variant="ghost"
            size="icon"
            aria-label={chatMode ? t('navigation.settings') : t('navigation.chats')}
            title={chatMode ? t('navigation.settings') : t('navigation.chats')}
            disabled={chatUnavailable}
            onClick={toggleMode}
            className={cn(!chatMode && 'bg-muted text-foreground')}
          >
            {chatMode ? <GearIcon /> : <ChatIcon />}
          </Button>
          {chatUnavailable && (
            <div
              role="tooltip"
              className="pointer-events-none absolute bottom-full right-0 z-50 mb-2 hidden w-52 rounded-md border border-border bg-popover p-2 text-xs text-popover-foreground shadow-md group-hover:block group-focus-within:block"
            >
              {t('navigation.noProjectsHint')}
            </div>
          )}
        </div>
        </div>
      </div>
    </aside>
  );
});
