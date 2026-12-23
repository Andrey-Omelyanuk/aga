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

/** Приложение вошедшего человека. Отдельно от AppLayout: данные запрашиваем
 *  только после входа — до него ядро отвечает 401, список проектов считался
 *  бы пустым, и сразу после входа человека уводило бы из чатов в проекты. */
const AuthorizedLayout = observer(() => {
  const location = useLocation();
  const navigate = useNavigate();
  // Чат, файлы, проекты, Spaces, Users, Teams и каталоги (Skills/Shortcuts) — во всю
  // высоту: без отступов и своей прокрутки у main, панели страницы скроллятся
  // сами (h-full).
  const fullBleed =
    /^\/(chat|files|config\/projects)(\/|$)/.test(location.pathname) ||
    location.pathname === '/spaces' ||
    location.pathname === '/config/users' ||
    location.pathname === '/config/teams' ||
    location.pathname === '/config/skills' ||
    location.pathname === '/config/shortcuts';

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
  // Список не загрузился (ядро перезапускается) — это не «проектов нет»:
  // адрес чата остаётся, перезагрузка страницы вернёт человека туда же.
  const [projectsReady, setProjectsReady] = useState(false);
  useEffect(() => {
    void projects.ready().then(() => setProjectsReady(true));
  }, [projects]);
  useEffect(() => {
    if (!projectsReady || projects.error) return;
    if (projects.items.length === 0 && /^\/chat(\/|$)/.test(location.pathname)) {
      navigate('/config/projects', { replace: true });
    }
  }, [projectsReady, projects.error, projects.items.length, location.pathname, navigate]);

  return (
    <AppContext.Provider value={{ activeProject }}>
      <div className="flex h-dvh overflow-hidden">
        <AppSidebar />
        {/* Телефон: на /chat весь экран занимает список чатов в сайдбаре. */}
        <div
          className={cn(
            'min-w-0 flex-1 flex-col overflow-hidden md:flex',
            /^\/chat\/?$/.test(location.pathname) ? 'hidden' : 'flex',
          )}
        >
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

const AppLayout = observer(() => {
  useMobX_ORM();

  const [ready, setReady] = useState(false);
  useEffect(() => {
    void me.init().then(() => setReady(true));
    // Реальное время: pub_sub сам ждёт результата входа и подключается только
    // вошедшему (отключается при выходе). Неудача деградирует молча (чат без
    // автообновления, см. историю).
    void pub_sub.init();
  }, []);

  if (!ready) {
    return <div className="h-dvh p-10 text-muted-foreground">Загрузка…</div>;
  }

  // Токена нет — UI только для участников, приложение не показываем.
  if (me.show_login && !me.anonymous) {
    return <LoginPage />;
  }

  return <AuthorizedLayout />;
});

export default AppLayout;
