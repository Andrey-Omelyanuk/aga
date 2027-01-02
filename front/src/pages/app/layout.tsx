import { observer } from 'mobx-react-lite';
import { Suspense, useEffect, useState } from 'react';
import { Outlet, useLocation, useNavigate } from 'react-router-dom';
import { NUMBER, ObjectInput } from 'mobx-model-ui';
import { Loading } from '@/components/core/Loading';
import { AppSidebar } from '@/components/core/AppSidebar';
import { BotLoginWarning } from '@/components/core/BotLoginWarning';
import { Toaster } from '@/components/core/Toaster';
import { cn } from '@/lib/utils';
import { AppContext } from '@/store-hooks';
import { firstProject, lastProject, Project } from '@/models/project';
import { useObjectInput, useQueryCacheSync } from '@/utils/mobx';
import useMobX_ORM from '@/utils/useMobX_ORM';
import me from '@/services/me';
import preferences from '@/services/preferences';
import pub_sub from '@/services/pub-sub';
import LoginPage from './login';
import StartPage from './start';

/** Список проектов загрузился: выбранный остаётся, а не выбранный или пропавший
 *  заменяет тот, где человек был в прошлый раз. */
function keepOrFirst(input: ObjectInput<Project>) {
  const items = input.options.items;
  // `set` нужен и прежнему значению: по нему срабатывает реакция.
  input.set((items.find((p) => p.id === input.value) ?? lastProject(items))?.id);
}

/** Приложение вошедшего человека. Отдельно от AppLayout: данные запрашиваем
 *  только после входа — до него ядро отвечает 401, список проектов считался
 *  бы пустым, и сразу после входа человек видел бы стартовый экран. */
const AuthorizedLayout = observer(() => {
  const location = useLocation();
  const navigate = useNavigate();
  // Чат, файлы, проекты, Spaces, Users, Teams и каталоги (Skills/Shortcuts) — во всю
  // высоту: без отступов и своей прокрутки у main, панели страницы скроллятся
  // сами (h-full).
  const fullBleed =
    /^\/(chat|files|config\/(projects|users|teams|skills|shortcuts))(\/|$)/.test(location.pathname) ||
    /^\/spaces(\/\d+)?\/?$/.test(location.pathname);

  const [projects] = useQueryCacheSync(Project, { autoupdate: true });
  // Активный проект — ObjectInput с URL-sync (?project=): выбор в сайдбаре,
  // на который реактивно смотрят чаты и страницы настроек.
  const activeProject = useObjectInput(
    () =>
      new ObjectInput(NUMBER(), {
        syncURL: 'project',
        options: projects,
        autoReset: keepOrFirst,
      }),
    true,
  );

  // Чужого номера из адреса в списке нет — он прежний выбор не затрёт.
  const openProject = projects.items.find((p) => p.id === Number(activeProject.value))?.id;
  useEffect(() => {
    if (openProject !== undefined) preferences.set('project', openProject);
  }, [openProject]);

  // Чат бывает только в проекте: пока проектов нет, на месте чатов —
  // стартовый экран с тем, что сделать до первого чата. Проект настроек есть
  // всегда и первым проектом не считается: админ открывает его сам.
  // Список не загрузился (ядро перезапускается) — это не «проектов нет»:
  // адрес чата остаётся, перезагрузка страницы вернёт человека туда же.
  const [projectsReady, setProjectsReady] = useState(false);
  useEffect(() => {
    void projects.ready().then(() => setProjectsReady(true));
  }, [projects]);
  const settings = projects.items.find((p) => p.is_settings);
  const inSettings = !!settings && Number(activeProject.value) === settings.id;
  const noProjects = projectsReady && !projects.error && !firstProject(projects.items) && !inSettings;
  const start = noProjects && /^\/chat(\/|$)/.test(location.pathname);

  return (
    <AppContext.Provider value={{ activeProject }}>
      <div className="flex h-dvh overflow-hidden">
        <AppSidebar noProjects={noProjects} />
        {/* Телефон: на /chat весь экран занимает список чатов в сайдбаре. */}
        <div
          className={cn(
            'min-w-0 flex-1 flex-col overflow-hidden md:flex',
            /^\/chat\/?$/.test(location.pathname) && !start ? 'hidden' : 'flex',
          )}
        >
          <BotLoginWarning />
          <main
            className={cn(
              'min-h-0 flex-1',
              fullBleed && !start ? 'overflow-hidden' : 'overflow-auto p-3 sm:p-5',
            )}
          >
            {start ? (
              <StartPage
                settings={settings}
                onOpenSettings={() => activeProject.set(settings?.id)}
                onCreated={() => {
                  // Сначала адрес: в нём мог остаться чат, которого больше нет,
                  // а выбранный проект допишется в адрес после загрузки списка.
                  navigate('/chat', { replace: true });
                  void projects.shadowLoad();
                }}
              />
            ) : (
              <Suspense fallback={<Loading />}>
                <Outlet />
              </Suspense>
            )}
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
    return <Loading />;
  }

  // Токена нет — UI только для участников, приложение не показываем.
  if (me.show_login && !me.anonymous) {
    return <LoginPage />;
  }

  return <AuthorizedLayout />;
});

export default AppLayout;
