import { observer } from 'mobx-react-lite';
import { Suspense, useEffect, useState } from 'react';
import { Outlet, useLocation, useNavigate } from 'react-router-dom';
import { autoResetId, NUMBER, ObjectInput } from 'mobx-model-ui';
import { AppSidebar } from '@/components/core/AppSidebar';
import { BotLoginWarning } from '@/components/core/BotLoginWarning';
import { Toaster } from '@/components/core/Toaster';
import { cn } from '@/lib/utils';
import { AppContext } from '@/store-hooks';
import { Project } from '@/models/project';
import { useObjectInput, useQueryCacheSync } from '@/utils/mobx';
import useMobX_ORM from '@/utils/useMobX_ORM';
import me from '@/services/me';
import pub_sub from '@/services/pub-sub';
import LoginPage from './login';

const AppLayout = observer(() => {
  useMobX_ORM();
  const location = useLocation();
  const navigate = useNavigate();
  // Чат, файлы, Spaces, Users, Teams и каталоги (Skills/Shortcuts) — во всю
  // высоту: без отступов и своей прокрутки у main, панели страницы скроллятся
  // сами (h-full).
  const fullBleed =
    /^\/(chat|files)(\/|$)/.test(location.pathname) ||
    location.pathname === '/spaces' ||
    location.pathname === '/config/users' ||
    location.pathname === '/config/teams' ||
    location.pathname === '/config/skills' ||
    location.pathname === '/config/shortcuts';

  const [ready, setReady] = useState(false);
  useEffect(() => {
    void me.init().then(() => setReady(true));
    // Реальное время: pub_sub сам ждёт результата входа и подключается только
    // вошедшему (отключается при выходе). Неудача деградирует молча (чат без
    // автообновления, см. историю).
    void pub_sub.init();
  }, []);

  const [projects] = useQueryCacheSync(Project, { autoupdate: true });
  // Активный проект — ObjectInput с URL-sync (?project=): выбор в сайдбаре,
  // на который реактивно смотрят чаты и страницы настроек.
  const activeProject = useObjectInput(
    () =>
      new ObjectInput(NUMBER(), {
        syncURL: 'project',
        options: projects,
        autoReset: autoResetId,
      }),
    true,
  );

  // Без проектов режим чатов недоступен: с /chat уводим в проекты, чтобы
  // человек сначала завёл проект (переключатель в сайдбаре остаётся выключен).
  const [projectsReady, setProjectsReady] = useState(false);
  useEffect(() => {
    void projects.ready().then(() => setProjectsReady(true));
  }, [projects]);
  useEffect(() => {
    if (!ready || !projectsReady) return;
    if (projects.items.length === 0 && /^\/chat(\/|$)/.test(location.pathname)) {
      navigate('/config/projects', { replace: true });
    }
  }, [ready, projectsReady, projects.items.length, location.pathname, navigate]);

  if (!ready) {
    return <div className="h-dvh p-10 text-muted-foreground">Загрузка…</div>;
  }

  // SSO включён и токена нет — UI только для участников, приложение не показываем.
  if (me.show_login && !me.anonymous) {
    return <LoginPage />;
  }

  return (
    <AppContext.Provider value={{ activeProject }}>
      <div className="flex h-dvh overflow-hidden">
        <AppSidebar />
        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          <BotLoginWarning />
          <main
            className={cn(
              'min-h-0 flex-1',
              fullBleed ? 'overflow-hidden' : 'overflow-auto p-3 sm:p-5',
            )}
          >
            <Suspense fallback={<div>Загрузка…</div>}>
              <Outlet />
            </Suspense>
          </main>
        </div>
        <Toaster />
      </div>
    </AppContext.Provider>
  );
});

export default AppLayout;
