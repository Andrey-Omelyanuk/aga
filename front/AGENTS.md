# front — Веб-клиент (SPA)

## Overview
React-приложение: UI к REST API ядра. Собирается Vite, раздаётся отдельным
сервисом (nginx). Отдельный деплой и образ — ядро его не знает. Эталон
структуры и паттернов — `infobiz/front/web` (BluePrint-приложение на
mobx-model-ui); здесь те же приёмы, адаптированные под Rust-API ядра и
shadcn/ui.

## Boundaries
- **Делает:** чаты проекта и настройки (Spaces, проекты, пользователи, команды,
  Skills, Shortcuts, LLM), профиль с личными файлами, страница входа. Страницы
  MCP (`/config/mcp`) и справки (`/config/help`) есть, но в меню их нет — только
  по адресу. Что на какой странице — в `pages/app/` и доменных `components/`;
  что человеку можно — «Модель доступа» в корневом AGENTS.md.
- **Не делает:** никакой бизнес-логики — всё через REST API ядра; не хранит
  состояние на сервере, не авторизует (только шлёт Bearer-токен). Станциями не
  управляет: только список, файлы и изменения.

Чего на страницах нет намеренно:
- **станции** — кнопок управления и деления по проектам: ими управляют
  агенты-админы, к проектам станции не привязаны;
- **публикации** проекта — кнопок «опубликовать» и «снять»: это делает
  агент-админ по просьбе в чате, здесь только ссылки и кто не отвечает;
- **сессии** — выбора станции и ссылки на изменения: у сессии станции нет;
- **агенты** — отдельной страницы: агент — пристройка к пользователю и
  настраивается в его деталях (`/config/users`);
- **удаление** проектов, агентов и файлов — в ядре его нет;
- **ключи** LLM, MCP и внешнего репозитория — ядро отдаёт только признак, что
  ключ задан; значение секрета проекта видит только админ по «Показать».

## Tech Stack
- React, TypeScript, Vite (сборка + дев-сервер), react-router.
- **axios** — HTTP-клиент (один инстанс, `services/http.ts`).
- **mobx-model-ui** — состояние и UI-модели: `@api`-модели, Repository/Adapter,
  Query, Variable/ObjectInput, формы.
- **centrifuge** — клиент реального времени (`services/pub-sub.ts`).
- Tailwind CSS 3 + shadcn/ui (тема zinc, Radix, class-variance-authority,
  tailwindcss-animate) — дизайн-система.
- Storybook — витрина компонентов; vitest — unit-тесты.
- nginx — раздача собранного `dist/` (`front/Dockerfile`).

## Architecture
```
front/
├── AGENTS.md            # этот уровень
├── index.html           # entry Vite; window.API_ENDPOINT (подставляется при старте)
├── Dockerfile           # build → nginx; replace-env.sh вписывает API_ENDPOINT
├── replace-env.sh       # sed <API_ENDPOINT> → $API_ENDPOINT в index.html
├── src/
│   ├── main.tsx         # маршруты (lazy-страницы), BrowserRouter
│   ├── index.css        # tailwind + тема shadcn (CSS-переменные :root/.dark), .link
│   ├── services/        # http (axios), http-adapter (@api + HttpAdapter),
│   │                    #   me (вход и токены), pub-sub (centrifuge)
│   ├── utils/           # useAction (действие + уведомление), useLoad (загрузка),
│   │                    #   mobx.ts (хуки Query), useMobX_ORM (URL-sync),
│   │                    #   toaster, dates, theme, throttle, useMediaQuery
│   ├── test/            # render.ts — общие render/type/click для тестов
│   ├── models/          # @api-модели по доменам (barrel в index.ts):
│   │                    #   core/ (User), project/ (Project, Team, Agent),
│   │                    #   workstation/, chat/ (Chat; feed.ts — лента из
│   │                    #   сообщений), files/ (FileBrowser)
│   ├── components/
│   │   ├── core/        # Page (гейт готовности Query), AppSidebar (+ SettingsMenu,
│   │   │                #   useProjectChats), SideList (список слева от деталей),
│   │   │                #   NameForm, LoadedList, Diff, UserName, Toaster
│   │   ├── project/ workstation/ chat/ files/   # доменные компоненты
│   │   │                # project/: проекты, команды, агент, каталог, LLM и MCP
│   │   │                #   (общее у них — connection.tsx)
│   │   │                # chat/: ChatList, ChatHeader, MessageFeed (MessageItem,
│   │   │                #   StepsBlock, MessageText, Artifacts), Composer, ThreadPanel
│   │   └── ui/          # shadcn/ui-примитивы (Button, Input, Textarea, Select,
│   │                    #   Card, Badge, Tabs, Dialog; ConfirmDialog — попап
│   │                    #   подтверждения разрушающих действий на Dialog)
│   ├── pages/
│   │   ├── app/         # layout.tsx и страницы; какая по какому адресу — main.tsx
│   │   └── 404.tsx
│   ├── store-hooks.ts   # AppContext: { activeProject } (ObjectInput)
│   └── lib/utils.ts     # cn() (tailwind-merge)
└── stories/             # *.stories.tsx (Storybook)
```

## Patterns
- **HTTP:** один axios-клиент (`services/http.ts`): `API_BASE` из
  `window.API_ENDPOINT` (старт контейнера) или fallback по hostname
  (`api.localhost` / `localhost:8080`); request-interceptor добавляет
  `Authorization: Bearer <token>` из `localStorage[aga_token]`; на 401 —
  `me.refresh()` молча обновляет токен по refresh-токену (`/auth/refresh` ядра;
  одновременные 401 ждут один общий запрос обновления — refresh-токен не
  тратится параллельно), при неудаче — `me.show_login = true`. `me.init()`
  выбрасывает токены только на 401 от `/users/me`: сеть/5xx/рестарт ядра не
  разлогинивают. `me.is_admin` (realm-роль admin или локальный режим) —
  показывать ли правку LLM/MCP и заморозку проектов (ядро и так отвечает 403).
- **Стили — только токены темы shadcn:** цвета берутся из CSS-переменных
  (`src/index.css`) через классы `bg-background`, `bg-card`, `bg-muted`,
  `text-foreground`, `text-muted-foreground`, `border-border`/`border-input`,
  `bg-primary text-primary-foreground`, `text-destructive`, фокус —
  `focus-visible:ring-1 ring-ring`; палитры Tailwind (`slate-*`, `blue-*`,
  `bg-white`) в компонентах не пишем. Исключения — статусы и диффы:
  полупрозрачные `emerald/amber/sky/red-500/10–15` + `dark:`-оттенок текста
  (варианты `Badge` ok/warn/info), и тёмные код-блоки (`zinc-900`). Акцент —
  бирюзовый `primary` (`primary-soft` — фон выбранного); янтарный `warning*`
  значит одно: чат ждёт человека. Ссылка-
  действие — класс `.link`. Сменить тему — заменить значения переменных
  (ui.shadcn.com/themes или tweakcn.com, экспорт для Tailwind v3); тёмная тема —
  класс `.dark` на `<html>`. API примитивов сохранено: `Button`
  `variant` primary (главное действие, по умолчанию) / secondary / outline /
  ghost / destructive / link, `asChild`; `Select` — нативный `<select>`, `Tabs`
  — навигация кнопками (не Radix Tabs).
- **Адаптивность (телефон / планшет / десктоп):** мобильная база, брейкпоинты
  Tailwind `md` (768, планшет) и `lg` (1024, десктоп). Слева — сайдбар
  (`AppSidebar`): чаты проекта либо меню настроек; на телефоне меню — узкой
  полосой значков. Чат и файлы — страницы во всю высоту (`fullBleed` в
  `pages/app/layout.tsx`: у `main` нет отступов и прокрутки, страница — `h-full`;
  высоту в пикселях не считаем): с `md` — две колонки, на телефоне —
  либо список, либо содержимое, «← Назад» (`common.back`) — `navigate('/chat')`
  / `fileBrowser.closeFile()`. Настройки «список + детали» — `ListWithDetails`,
  всегда две колонки; у проектов на телефоне — что-то одно. Список чатов на
  телефоне — боковая панель во всю ширину, открытый чат её прячет; нить на
  `lg+` — колонка справа, уже — поверх чата. Действия у сообщения — по
  наведению, на сенсорном экране (`hover: none`) — кнопкой «⋯». Высоты — `dvh`, не `vh`
  (на телефоне `100vh` уходит под панель браузера). Поля ввода — `text-base
  md:text-sm` (iOS зумит страницу при фокусе на поле мельче 16px). Отступы
  `main` — `p-3 sm:p-5`.
- **Разрушающие действия — через подтверждение:** удаление агента,
  члена команды, подключения к LLM и MCP-сервера — `ConfirmButton`
  (`components/ui/ConfirmButton.tsx`, попап `ConfirmDialog`); действие только
  после «Удалить»; свой текст попапа — `dialogTitle`/`dialogMessage`.
- **Вход (гейт):** `me.init()` читает токены из фрагмента URL
  (`#token=...&refresh=...`), берёт режимы входа из `GET /auth/config` и
  пробует `GET /users/me` — это и проба доступа, и данные текущего
  пользователя: 401 без токена → layout показывает полноэкранную страницу
  входа (`pages/app/login.tsx`, форма логин/пароль и кнопка SSO, если он
  включён), приложение скрыто; 200 без токена — анонимный режим (вход
  выключен), UI открыт. `needs_admin` в режимах входа — учёток ещё нет: вместо
  входа та же страница создаёт первого админа. С токеном та же проба валидирует его (просроченный
  сначала молча обновляется; если refresh-токена нет или он истёк —
  удаляется → экран входа). Текущий пользователь хранится в `me.user` и
  виден внизу сайдбара; «Выйти» — на странице профиля (`me.logout()` →
  `/auth/logout` ядра: сброс HttpOnly-куки и end-session Keycloak, если
  SSO настроен).
- **Без проектов — стартовый экран** (`pages/app/start.tsx`): `layout.tsx`
  показывает его вместо страниц `/chat*`, только когда список проектов
  загрузился и пуст (ошибка загрузки — не «проектов нет»); сайдбар тогда без
  списка чатов.
- **Модели:** класс + `@api('endpoint')` + `@model`; поля через `@id`/`@field`.
  `@api` назначает `defaultRepository.adapter = new HttpAdapter(endpoint)`
  (декоратор снизу-вверх: сначала `@model`, потом `@api`). Ручных registry нет.
- **Запросы к API — только через модели:** компоненты и страницы не импортируют
  `services/http`. CRUD — `@api`-модели; остальное — функции домена рядом с
  моделями: `models/project/api.ts` (`llmApi`, `mcpApi`, `teamApi`,
  `agentApi`, `projectApi`, `catalogApi`), `models/chat` (`messageApi`, `loadChatDetail`),
  `models/workstation/api.ts` (`loadChanges`), артефакты сообщений — из
  детали чата (`message.artifacts`, без запроса на сообщение), `models/files`
  (`fileBrowser.listDir`/`openFile` — устаревший ответ отбрасывается). Тесты
  мокают `@/services/http` — функции моделей ходят через него же.
- **HttpAdapter** (`services/http-adapter.ts`): JSON (не multipart — ядро Rust).
  URL строится как `endpoint/{id}/{action}/`. Счётчика и `distinct` в API ядра
  нет — эти методы бросают ошибку.
- **Запросы:** страницы собирают Query через хуки `useQuery/
  useQueryCacheSync` (`utils/mobx.ts`); фильтры — `EQ/IN/AND` над Variable.
  `Page` ждёт готовности переданных Query.
- **Ввод:** `Variable`/`ObjectInput` с `syncURL`; URL-синхронизация —
  `useMobX_ORM()` (однажды в `pages/app/layout.tsx`): конфигурирует
  `config.UPDATE_SEARCH_PARAMS`/`config.WATCH_URL_CHANGES`.
- **Данные не из моделей** (история, ветки, публикации) — `useLoad(load, deps)`:
  отбрасывает устаревший ответ, отдаёт `data`/`failed`/`reload`. Список из него
  показывает `LoadedList` (загрузка, ошибка, пусто).
- **Действия — `useAction`:** `act(действие, ключ успеха, ключ отказа)` сам
  показывает уведомление с причиной от ядра и возвращает, удалось ли. Своих
  `try/catch` с тостером в компонентах не пишем.
- **Раздел «список + детали»:** `ListWithDetails` + `SideList` (строки, поиск и
  формы в `header`, кнопки строки в `actions`).
- **Формы — нативный `<form onSubmit>`:** Enter работает сам; кнопке, которая не
  отправляет, нужен `type="button"`. Одно имя (создать, переименовать) —
  `NameForm`; подключения LLM и MCP — `ConnectionForm`/`KeyField`.
- **Иконки** — `lucide-react`; исключение — `BotIcon` в `UserName`.
- **Активный проект:** `ObjectInput` с `options=projects`, `syncURL='project'`,
  `autoReset=autoResetId` — создаётся в layout, раздаётся через `AppContext`;
  по нему сайдбар показывает чаты.
- **Уведомления:** `utils/toaster.ts` + `<Toaster/>` в layout (вместо `alert`).
- **Чат:** `useQuery(Chat, {autoupdate:true})` для списка; текущий чат —
  `loadChatDetail(id)` (`GET /chats/:id` отдаёт обёртку `{chat, messages,
  participants, threads}` — разворачивается в плоский объект модели; нити —
  рекурсивно своими сообщениями и вложенными нитями). Обновления — по
  websocket: `pub_sub.on_message` на общем канале `common` перезагружает деталь
  открытого чата (и когда сообщение появилось в одной из его нитей) и список;
  перезагрузки идут через `utils/throttle` (первое событие — сразу, всплеск в
  окне 0,5 с / 1 с — одним повтором), а не по запросу на событие;
  polling'а нет (см. историю chat-websocket-centrifuge).
- **Обновление access-токена** — `/auth/refresh` по refresh-токену
  (`aga_refresh`), не кросс-сайтовым silent-iframe: браузеры блокируют
  third-party cookies.

## Non-Obvious Rules
- **Бот помечается значком, а не человек с агентом:** имя пользователя
  рисует `UserName` — у `kind = 'bot'` (бот, заведённый админом в aga) после
  имени маленький значок `BotIcon` (aria-label «бот»). Человек, включивший
  своего агента на время отсутствия, значка не получает: его агент отвечает
  от его имени, и это намеренно не подсвечивается. Человек, вошедший учёткой
  Keycloak (если включён опциональный SSO) с логином бота, работает под
  ботом — `BotLoginWarning` предупреждает об этом.
- **`safelist: ['dark']` в `tailwind.config.ts` обязателен:** класс `.dark`
  ставится в рантайме и в исходниках не встречается — без safelist Tailwind 3
  выкидывает блок `.dark { --… }` из `index.css`, и тёмная тема молча не
  включается.
- **Правки с горячей перезагрузкой — `make front-dev`:** vite запускается на
  хосте, а адрес стенда (`http://dev.<стенд>.localhost`) временно ведёт на него;
  без неё стенд отдаёт собранный образ, правки приезжают с `make up`.
- **После смены `tailwind.config.ts` перезапусти `make front-dev`:** vite держит
  старый конфиг, новые токены (`border-border` и т.п.) дают 500 на `index.css`.
- **Справка Help — статическая документация, не данные:** `ConfigHelpPage`
  (`/config/help`, `components/settings/HelpContent` + `TeamDiagram` +
  `ErDiagram`) не ходит к API и не зависит от настроенного — текст и диаграммы
  одинаковы при любой настройке платформы. Диаграммы — HTML-разметка без
  библиотек диаграмм: состав команды с агентами пользователей (`TeamDiagram`) и связи
  сущностей конфига (`ErDiagram`). Язык справки (ru/en, по умолчанию ru)
  хранится в localStorage (`aga_help_lang`), поэтому переживает переходы по
  страницам.
- **Changes — только просмотр, ничего не пишет:** страница
  `pages/app/changes.tsx` читает `GET /workstations/:id/changes` и рендерит
  unified-дифф (meta серым, `@@`-хунки заголовками, `+`/`-` зелёным/красным);
  коммитить и пушить в ней нечего — кнопок записи нет. Открывается ссылкой
  «Изменения» со станции в списке станций; у сессии станции нет, поэтому на
  странице сессии ссылки нет.
- **Подсветка кода в просмотрщике файлов** (`components/files/FileViewer.tsx`
  + `utils/highlight.ts`): текст рендерится `highlightText` через highlight.js
  по языку из `langFor`; markdown-файлы показываются как исходник с подсветкой
  (не рендерятся документом); неизвестный/plaintext — экранированный текст без
  токенов. Берём common-набор highlight.js (а не полный ~1 МБ), языки
  `dockerfile`/`protobuf` (их нет в common) регистрируем вручную.
- **Лента чата — `models/chat/feed.ts` + `MessageFeed`:** `buildFeed` собирает
  сообщения в группы (один автор подряд, пауза не больше десяти минут, тот же
  день), а подряд идущие `kind = 'step'` — в один свёрнутый блок
  (`StepsBlock`: сколько команд; внутри команда и вывод из `hidden`). Шаг — не
  реплика: `data-testid="step"`, не `message`, ответить на него и начать от него
  нить нельзя. Лента открывается с конца и держится низа, пока человек сам не
  прокрутил вверх, — тогда о новом говорит кнопка «Новые сообщения».
- **Текст сообщения — markdown, но чужое содержимое само не загружается:**
  `MessageText` показывает картинку ссылкой (иначе текст агента мог бы дёргать
  чужой адрес из браузера читателя), одиночный перевод строки — это перенос,
  `@имя` подсвечено только у существующих пользователей.
- **Артефакт, повторяющий ответ, не показывается:** рантайм кладёт итог работы
  и в сообщение, и в артефакт `result` — `Artifacts` скрывает дубль.
- **Нити — в панели справа (`ThreadPanel`):** под сообщением-источником —
  ссылка с заголовком нити (`title` её первого сообщения) и числом сообщений
  либо «Ждёт ответа». Панель показывает одну нить; вложенная открывается в ней
  же, «←» возвращает на уровень выше. Начало нити — форма в панели
  (`POST /messages/:id/thread`), «В основной чат» — `POST
  /messages/:id/to-parent`; копия в родителе несёт `thread_of_id` — ссылку «Из
  нити: …», клик открывает нить любой глубины (`findThreadPath`).
- **Скрытая часть сообщения (`hidden`)** — под текстом кнопка «Показать
  заметку», по умолчанию свёрнуто. Заполняет её не UI, а ядро — по сокращениям
  `/имя` при отправке; фронт поле не шлёт. Сокращения — страница Config
  `Shortcuts` на том же `CapabilityEditor`/`capabilityHistory`, что Skills (вид
  берётся из пути: `/config/shortcuts`, `/shortcuts/:id/history`).
- **Ответ на сообщение — тем же полем ввода:** «Ответить» ставит над текстом
  пометку, на что ответ (Escape или «✕» снимает), отправка —
  `POST /chats/:id/messages` с `parent_id` (без отдельного эндпоинта). Так
  человек закрывает вопрос агента (`ask_human`): ядро по `parent_id` находит
  ожидающий запрос и продолжает агента. Обычное сообщение без «Ответить»
  вопрос не закрывает.
- **Поле ввода хранит черновик по чату** (`Composer`, до перезагрузки
  страницы): монтировать с `key={chatId}`.
- **Состояния чата считает ядро:** `pending_question`, `working`, `unread`,
  `last_message` — в списке `/chats`, `can_write` и `working` — в детали. Имена
  «работает» — это пользователи: что за человека отвечает агент, интерфейс
  намеренно не подчёркивает (см. значок бота выше). «Прочитано» страница
  отправляет сама (`POST /chats/:id/read`), только пока вкладка видна.
- **Тема (`utils/theme.ts`):** выбор (светлая, тёмная, «как в
  системе») — в `localStorage[aga_theme]`, без выбора — светлая; `theme.init()` в `main.tsx` ставит `.dark` на `<html>` до первой
  отрисовки.
- **`@api` работает через статику:** декоратор присваивает
  `cls.defaultRepository.adapter` (не через `getModelDescriptor().defaultRepository` —
  в mobx-model-ui 0.4.1 дескриптор его не имеет).
- **`Input` не экспортируется** из mobx-model-ui 0.4.1 — используем `Variable`.
  `required` — свойство TypeDescriptor (`STRING({required:true})`), не аргумент
  Variable.
- **`updateFromRaw` не затирает отсутствующие поля** — поэтому повторные
  загрузки списка `/chats` (без `messages`/`participants`) не стирают сообщения,
  подтянутые деталью.
- **API детали чата — обёртка:** `GET /chats/:id` → `{chat, messages,
  participants}`, список → плоские строки. Модель совпадает со списком;
  деталь разворачивает `loadChatDetail` (`models/chat/Chat.ts`).
- **API_ENDPOINT / PUBSUB_ENDPOINT в runtime:** index.html содержит
  `window.API_ENDPOINT = '<API_ENDPOINT>'` и `window.PUBSUB_ENDPOINT =
  '<PUBSUB_ENDPOINT>'`; Dockerfile/`replace-env.sh` подставляют значения при
  старте контейнера (экранируя для JS-строки и sed); на стенде они пустые.
  Пусто — fallback по hostname.
- **`WS` pub-sub:** клиент centrifuge (`services/pub-sub.ts`) подключается к
  центрифуго по `wsUrl` (`services/endpoints.ts`): `PUBSUB_ENDPOINT` или fallback
  адрес pub-sub стенда (`pub-sub.<стенд>.localhost`; `wss` на
  https). `pub_sub.init()` зовётся в layout вместе с `me.init()`, но
  подключение держит реакция на вход: только вошедшему (или анонимному
  режиму), при выходе — отключение; 401/404 на `/connection-jwt/` —
  `UnauthorizedError`, без бесконечных переподключений на экране входа. Событие
  из нити любой глубины перезагружает открытый чат (`collectThreadIds`). Один общий канал `common` для всех
  аутентифицированных — connection-JWT ядро выдаёт на `/connection-jwt/` (право
  на канал в токене). Подключение деградирует молча: центрифуго недоступен —
  чат открывается, но без автообновления (polling'а нет). Токен для pub-sub
  берётся из `http` (тот же axios).

## Verification
- Локально: `make run-front` (vite dev) — страница грузится без ошибок консоли;
  API-запросы уходят на ядро.
- Unit (vitest): `npm test` / `make front-test`. Тесты лежат рядом с кодом
  (`*.test.ts(x)`), имена — утверждения о поведении; список здесь не ведём,
  иначе он устаревает. Отрисовка, ввод и нажатия — из `src/test/render.ts`.
- Сборка: `npm run build` (tsc --noEmit + vite build) без ошибок.
- Линт: `npm run lint` / `make front-lint` (ESLint 10, `eslint.config.js`:
  рекомендованные JS/TS, `react-hooks/rules-of-hooks` — ошибка,
  `exhaustive-deps` и `any` — предупреждения) без ошибок; типы —
  `npm run typecheck` / `make front-typecheck`. i18n: `i18n/keys.test.ts`
  проверяет, что каждый ключ `'раздел.ключ'` из кода есть в en и ru.
- Компоненты: `stories/` — у каждого экранного/переиспользуемого компонента
  есть `*.stories.tsx`; Storybook строится без ошибок (`npm run build-storybook`).
- Стенд: `make verify` — SPA отвечает, ядро пускает её по CORS.
- Критерий готовности: фреймворк компилируется, тесты проходят, станции
  показываются с описаниями, сессии открываются по проекту, персонал
  показывается, есть логин-ссылка.

## Dependencies
- Ядро aga (`main/`) — REST API + `/auth/*`.
- npm-пакеты: react, axios, centrifuge, mobx, mobx-model-ui, react-router-dom,
  tailwind, shadcn/ui (clsx, tailwind-merge, class-variance-authority,
  @radix-ui/react-slot, @radix-ui/react-dialog, tailwindcss-animate), lucide-react,
  storybook, vitest.
- nginx (образ), стенд — `infra/k8s/`.