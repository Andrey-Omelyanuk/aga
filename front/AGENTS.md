# front — Веб-клиент (SPA)

## Overview
React-приложение: UI к REST API ядра. Собирается Vite, раздаётся отдельным
сервисом (nginx). Отдельный деплой и образ — ядро его не знает. Эталон
структуры и паттернов — `infobiz/front/web` (BluePrint-приложение на
mobx-model-ui); здесь те же приёмы, адаптированные под Rust-API ядра и
shadcn/ui.

## Boundaries
- **Делает:** вкладки Воркстейшны / Сессии / Файлы / Чат / Config
  (второе топ-меню: Проекты / Env / Users / Skills / Shortcuts / Teams / Agents / LLM / MCP / Help;
  «Проекты» живёт в Config — `/config/projects`, старый `/projects` редиректит туда); создание
  проектов (сразу с командой, где состоит автор; админу — любая) и смена
  команды проекта (только глобальный админ), открытие/закрытие сессий,
  просмотр станций и персонала; активный проект в шапке (ObjectInput c
  URL-sync `?project=`); на странице станций — один список (станции к
  проектам не привязаны): `ws-<id>` и имя, состояние, держатель или
  «Свободна», гости (без папок: гость работает наравне с держателем),
  описание (его пишут держатель и гости), ссылки
  «Файлы» (`/files?ws=<id>` — страница файлов открывает эту станцию) и
  «Изменения» (`/workstations/:id/changes`); у занятой станции админ видит
  «Освободить» (`POST /workstations/:id/release` — держатель и гости уходят,
  файлы и описание остаются); сессии открываются на странице «Сессии» по
  активному проекту без выбора станции (`POST /sessions` с `project_id`,
  `openSession` в `models/chat`) — станцию под работу займёт агент; просмотр
  содержимого проекта воркстейшна (дерево файлов, текст с подсветкой
  синтаксиса по расширению, картинки/видео/аудио через blob-URL); страница
  Changes (`/workstations/:id/changes`) — изменения
  проекта воркстейшна от начала ветки: unified-дифф из git ядра против
  дефолтной ветки, новый/изменённый/удалённый файлы цветом, «Изменений нет»
  при чистом репо (у сессии станции нет — ссылки на изменения на странице
  сессии нет, они открываются со станции); вкладка «Config» (второе топ-меню с вариантами страниц: Env —
  публичный SSH-ключ aga (копирование; ключ задаёт админ в env ядра), Users —
  персонал, Skills — каталог скиллов с единственным текущим
  содержимым (правка перезаписывает его и пишется в историю), Users —
  люди из SSO и боты (значок у имени), деактивированные помечены; админ
  заводит бота и активирует/деактивирует пользователей, Shortcuts —
  глобальный перечень сокращений (`/имя` → текст в скрытую часть сообщения)
  с той же историей и списком «Удалённые»: слева столбец со
  всеми записями (клик переключает, у каждой — удаление через попап
  подтверждения `ConfirmDialog` и переход к истории), справа — редактор
  выбранной записи с переключателем «Правка/Просмотр»: markdown рендерится
  компонентом
  `Markdown` (`react-markdown` + GFM + `rehype-highlight`, тёмные код-блоки
  со светлой подсветкой github-dark; переиспользуем его везде, где нужен
  рендер markdown и кода), список «Удалённые»
  (удалённые записи переживают в истории), Teams — команды (`/config/teams`):
  слева список (члены без ролей, проекты команды), создание команды — только
  глобальный админ (он станет её членом), справа — состав выбранной,
  проекты и история состава (кто, когда, кого добавил или убрал); добавление
  и удаление членов — только глобальному админу, остальным просмотр; Agents —
  агенты (`/config/agents`): слева список (пользователь агента, включён/
  выключен, кратко правила, инструменты, скиллы) с выключателем — у
  пользователя агента; админ выключает любого, включает агента бота;
  привязка — к себе («себе (@имя)»), админу ещё и к боту без агента;
  справа — настройки выбранного (правила, подключение к LLM, лимит шагов,
  инструменты, скиллы и MCP-серверы каталога чекбоксами по имени; пользователь
  агента не меняется, удаления нет), правит пользователь агента, а агента
  бота — админ (`canConfigure`), остальным просмотр; LLM — подключения к LLM:
  список (название, url API, признак «ключ задан» — сам ключ ядро не отдаёт,
  модель, режим инструментов — флажок «Tool calling»; снят — запасной
  текстовый режим), создание, правка и удаление, а также форма выбора
  дефолтной LLM — одно из подключений (к нему ходят агенты без своего
  подключения); выбор можно снять; менять может только админ — остальным
  список только для чтения); MCP — каталог
  MCP-серверов (`/config/mcp`): название, транспорт http (url + ключ Bearer)
  или stdio (команда в воркстейшне агента), создание, правка, удаление (только
  админ; ключ так же write-only);
  «Проверить» у http-сервера — подключение и список его инструментов
  (`GET /mcp-servers/:id/tools`, ошибка — текстом); страница истории на
  конкретную запись (`/skills/:id/history`, `/commands/:id/history`) — кто, когда
  и что сделал, по порядку, с диффом содержимого к предыдущей записи (только
  изменённые строки, компонент `Diff` на jsdiff); страница Help (`/config/help`) —
  статическая справка о команде и агентах (диаграмма состава команды), о составе
  всего конфига и о связях сущностей конфига (ERP-диаграмма), на русском и
  английском с переключателем; отправка сообщений, нити
  (свёрнутые у сообщения по заголовку, с раскрытием, отправкой в родителя и
  началом нити от сообщения), артефакты,
   раскрытие скрытой части сообщения (ссылка «скрытое» под текстом),
    ответ на сообщение (действие «↩ ответить» → сообщение с `parent_id` — так
    человек отвечает на вопрос агента `ask_human`); вход через SSO.
- **Не делает:** никакой бизнес-логики — всё через REST API ядра (`/users`,
  `/chats`, `/messages`, `/teams`, `/agents`, `/workstations`, `/projects`). Не хранит
  состояние на сервере, не авторизует (только шлёт Bearer-токен ядру).
  Управление станциями (создание/удаление) из интерфейса недоступно —
  станции поднимает админ внешне; занимают их агенты (инструменты ядра).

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
│   │                    #   me (SSO-токен), pub-sub (centrifuge)
│   ├── utils/           # mobx.ts (хуки), useMobX_ORM (URL-sync), toaster,
│   │                    #   dates/html; barrel index.ts
│   ├── models/          # @api-модели по доменам (barrel в index.ts):
│   │                    #   core/ (User), project/ (Project, Team, Agent),
│   │                    #   workstation/, chat/ (Chat), files/ (FileBrowser)
│   ├── components/
│   │   ├── core/        # Page (гейт готовности Query), AppHeader, Toaster,
│   │   │                #   UserName (имя + значок бота), BotLoginWarning,
│   │   │                #   inputs/ (StringInput, SelectInput, DeleteObjectButton)
│   │   ├── project/ workstation/ chat/ files/   # доменные компоненты
│   │   │                # project/: TeamList + TeamEditor, AgentList + AgentEditor
│   │   └── ui/          # shadcn/ui-примитивы (Button, Input, Textarea, Select,
│   │                    #   Card, Badge, Tabs, Dialog; ConfirmDialog — попап
│   │                    #   подтверждения разрушающих действий на Dialog)
│   ├── pages/
│   │   ├── app/         # layout.tsx + projects/teams/agents/workstations/sessions/
│   │   │                #   personnel/files/chat/settings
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
  показывать ли правку LLM/MCP и удаление проектов (ядро и так отвечает 403).
- **Стили — только токены темы shadcn:** цвета берутся из CSS-переменных
  (`src/index.css`) через классы `bg-background`, `bg-card`, `bg-muted`,
  `text-foreground`, `text-muted-foreground`, `border-border`/`border-input`,
  `bg-primary text-primary-foreground`, `text-destructive`, фокус —
  `focus-visible:ring-1 ring-ring`; палитры Tailwind (`slate-*`, `blue-*`,
  `bg-white`) в компонентах не пишем. Исключения — статусы и диффы:
  полупрозрачные `emerald/amber/sky/red-500/10–15` + `dark:`-оттенок текста
  (варианты `Badge` ok/warn/info), и тёмные код-блоки (`zinc-900`). Ссылка-
  действие — класс `.link`. Сменить тему — заменить значения переменных
  (ui.shadcn.com/themes или tweakcn.com, экспорт для Tailwind v3); тёмная тема —
  класс `.dark` на `<html>`. API примитивов сохранено: `Button`
  `variant` primary (главное действие, по умолчанию) / secondary / outline /
  ghost / destructive / link, `asChild`; `Select` — нативный `<select>`, `Tabs`
  — навигация кнопками (не Radix Tabs).
- **Адаптивность (телефон / планшет / десктоп):** мобильная база, брейкпоинты
  Tailwind `md` (768, планшет) и `lg` (1024, десктоп). Шапка: на `lg+` — одна
  строка; уже — логотип, проект, язык и юзер первой строкой, меню второй —
  прокручиваемой полосой (`no-scrollbar`, активный пункт прокручивается в вид),
  так же подменю Config. Чат и файлы — страницы во всю высоту (`fullBleed` в
  `pages/app/layout.tsx`: у `main` нет отступов и прокрутки, страница — `h-full`;
  от высоты шапки ничего не считаем): с `md` — две колонки, на телефоне —
  либо список, либо содержимое, «← Назад» (`common.back`) — `navigate('/chat')`
  / `fileBrowser.closeFile()`. Редакторы список+деталь (Skills/Shortcuts,
  Teams, Agents) — на `lg+` две колонки, уже — стопкой. Высоты — `dvh`, не `vh`
  (на телефоне `100vh` уходит под панель браузера). Поля ввода — `text-base
  md:text-sm` (iOS зумит страницу при фокусе на поле мельче 16px). Отступы
  `main` — `p-3 sm:p-5`.
- **Разрушающие действия — через подтверждение:** удаление проекта, агента,
  члена команды, подключения к LLM и MCP-сервера — `ConfirmButton`
  (`components/ui/ConfirmButton.tsx`, попап `ConfirmDialog`); действие только
  после «Удалить».
- **Вход (гейт):** `me.init()` читает токены из фрагмента URL
  (`#token=...&refresh=...`), сохраняет в localStorage и пробует `GET /users/me`
  — это и проба доступа, и данные
  текущего пользователя: 401 без токена → ядро требует SSO — layout показывает
  полноэкранную страницу входа (`pages/app/login.tsx`), приложение скрыто;
  200 без токена — локальный режим без SSO (аноним-супер), UI открыт.
  С токеном та же проба валидирует его (просроченный сначала молча
  обновляется; если refresh-токена нет или он истёк — удаляется → экран входа).
  Текущий пользователь хранится в `me.user` и выводится в шапке (`AppHeader`)
  с кнопкой «Выйти» (`me.logout()` → `/auth/logout` ядра: сброс HttpOnly-куки
  и end-session Keycloak, если настроен).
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
- **HttpAdapter** (`services/http-adapter.ts`): JSON (не multipart — ядро Rust),
  методы `create/update/delete/get/action/modelAction/find/load/getTotalCount/
  getDistinct` + `getURLSearchParams`. URL строится как `endpoint/{id}/{action}/`.
- **Запросы:** страницы собирают Query через хуки `useQuery/useQueryPage/
  useQueryCacheSync` (`utils/mobx.ts`); фильтры — `EQ/IN/AND` над Variable.
  `Page` ждёт готовности переданных Query.
- **Ввод:** `Variable`/`ObjectInput` с `syncURL`; URL-синхронизация —
  `useMobX_ORM()` (однажды в `pages/app/layout.tsx`): конфигурирует
  `config.UPDATE_SEARCH_PARAMS`/`config.WATCH_URL_CHANGES`.
- **Формы:** встроенные mobx-model-ui (`SaveObjectForm`, `DeleteObjectForm`,
  `ActionObjectForm`); `useForm` держит жизненный цикл формы.
- **Активный проект:** `ObjectInput` с `options=projects`, `syncURL='project'`,
  `autoReset=autoResetId` — создаётся в layout, раздаётся через `AppContext`;
  на него реактивно смотрят страницы (фильтры воркстейшнов/сессий).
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
- **Вход:** `me.init()` читает токены из фрагмента URL (`#token=...&refresh=...`);
  после входа —
  в localStorage; без токена и с включённым SSO ядра — полноэкранная страница
  входа (`pages/app/login.tsx`), приложение не рендерится (см. «Вход (гейт)» выше).
  Обновление access-токена — `/auth/refresh` по refresh-токену (`aga_refresh`),
  не через кросс-сайтовый silent-iframe (браузеры блокируют third-party cookies).

## Non-Obvious Rules
- **Бот помечается значком, а не человек с агентом:** имя пользователя
  рисует `UserName` — у `kind = 'bot'` (бот, заведённый админом в aga) после
  имени маленький значок `BotIcon` (aria-label «бот»). Человек, включивший
  своего агента на время отсутствия, значка не получает: его агент отвечает
  от его имени, и это намеренно не подсвечивается. Человек, вошедший учёткой
  Keycloak с логином бота, работает под ботом — `BotLoginWarning` под шапкой
  предупреждает об этом.
- **`safelist: ['dark']` в `tailwind.config.ts` обязателен:** класс `.dark`
  ставится в рантайме и в исходниках не встречается — без safelist Tailwind 3
  выкидывает блок `.dark { --… }` из `index.css`, и тёмная тема молча не
  включается.
- **Смена `tailwind.config.ts` в dev-стенде — перезапуск `aga-front`**
  (`docker restart aga-front`): vite в контейнере держит старый конфиг, новые
  токены (`border-border` и т.п.) дают 500 на `index.css`.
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
- **Нити в MessageList:** нити (дочерние чаты) свёрнуты у сообщения-источника
  и показываются по заголовку — `title` их первого сообщения. Раскрытие
  показывает сообщения нити, ввод сообщения в нить и действие «в родителя»
  (`POST /messages/:id/to-parent`); начало нити — форма у сообщения
  (`POST /messages/:id/thread`). Копия сообщения нити в родителе несёт
  `thread_of_id` — ссылку «из нити от сообщения #N», клик раскрывает нить у
  источника (chain-раскрытие вложенных нитей). После любого действия деталь
  перезагружается через `onChanged`.
- **Скрытая часть сообщения:** `MessageList` показывает у сообщения с непустым
  `hidden` ссылку «скрытое» под текстом; по клику заметка разворачивается
  (своё состояние у строки, по умолчанию свёрнуто). Заполняет `hidden` не UI, а
  ядро — по сокращениям `/имя` при отправке; фронт поле не шлёт. Сокращения —
  страница Config `Shortcuts` на том же `CapabilityEditor`/`capabilityHistory`,
   что Skills (вид берётся из пути: `/config/shortcuts`,
   `/shortcuts/:id/history`).
 - **Ответ на сообщение (`↩ ответить`):** у любого сообщения (в корне и в нити)
   — действие «↩ ответить», открывающее инлайн-форму (`ReplyForm`); отправка —
   `POST /chats/:id/messages` с `parent_id` на источник (обычное сообщение чата,
   без отдельного эндпоинта). Так человек закрывает вопрос агента (`ask_human`):
   ядро по `parent_id` находит pending-запрос и продолжает агента. Скрытая часть
   шагов агента (вывод команд) разворачивается ссылкой «скрытое» как у сокращений.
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
  старте контейнера (экранируя для JS-строки и sed; k8s: `env` в deployment).
  Пусто — fallback по hostname.
- **Действия воркстейшнов/сессий** — `model.action(name, kwargs)` →
  `POST endpoint/{id}/{name}/`. После действия страница перезагружает Query
  (`shadowLoad()`), т.к. ядро не всегда возвращает обновлённый объект.
- **`WS` pub-sub:** клиент centrifuge (`services/pub-sub.ts`) подключается к
  центрифуго по `pubSubUrl()`: `PUBSUB_ENDPOINT` или fallback
  `ws(s)://pub-sub.localhost[:порт страницы]` (dev-compose и k8s; `wss` на
  https). `pub_sub.init()` зовётся в layout вместе с `me.init()`, но
  подключение держит реакция на вход: только вошедшему (или локальному режиму
  без SSO), при выходе — отключение; 401/404 на `/connection-jwt/` —
  `UnauthorizedError`, без бесконечных переподключений на экране входа. Событие
  из нити любой глубины перезагружает открытый чат (`collectThreadIds`). Один общий канал `common` для всех
  аутентифицированных — connection-JWT ядро выдаёт на `/connection-jwt/` (право
  на канал в токене). Подключение деградирует молча: центрифуго недоступен —
  чат открывается, но без автообновления (polling'а нет). Токен для pub-sub
  берётся из `http` (тот же axios).

## Verification
- Локально: `make run-front` (vite dev) — страница грузится без ошибок консоли;
  API-запросы уходят на ядро.
- Unit (vitest): список станций (`components/workstation/workstation-list.test.tsx`
  — держатель, гости и описание каждой станции видны, ссылки «Файлы» и
  «Изменения» у станции, админ освобождает занятую станцию, участнику кнопки
  нет), страница станций (`pages/app/workstations.test.tsx` — один список без
  деления по проектам), страница сессий (`pages/app/sessions.test.tsx` —
  сессия открывается по проекту без выбора станции), страница файлов
  (`pages/app/files.test.tsx` — `?ws=<id>` открывает станцию), утилиты
  (`html.test.ts`, `file-browser.test.ts`, `highlight.test.ts` — подсветка кода
  по языку токенами, экранирование HTML в коде, plaintext/неизвестный язык без
  подсветки), просмотрщик файлов
  (`components/files/file-viewer.test.tsx` — текстовый файл с подсветкой по
  расширению, markdown как исходник с подсветкой без рендера документа,
  неизвестное расширение без подсветки, «назад» закрывает файл), страница команд
  (`project/teams.test.tsx` — команды с составом, ролями и проектами; админ
  команды правит роли и состав, участник только видит), страница агентов
  (`project/agents.test.tsx` — агенты с пользователем, состоянием и
  настройками; выключатель у пользователя агента и у админа, не у других;
  настройки правит только админ), список подключений к LLM
  (`project/llm-list.test.tsx` — название, url, признак ключа (не сам ключ)
  и модель видны; форма выбора дефолтной LLM: подключения и пустой вариант;
  не админу — только просмотр; правка оставляет/заменяет/удаляет скрытый
  ключ), каталог MCP (`project/mcp-list.test.tsx` — то же для серверов), редактор каталога
  (`project/capability-editor.test.tsx` — список слева, выбор записи открывает
  редактор справа, ссылка на историю, список «Удалённые» с открываемой
  историей, вид Shortcuts: заголовок создания и история ведут на /shortcuts), страница истории
  (`pages/app/capability-history.test.tsx` — изменения одной записи по порядку:
  кто, когда и что сделал, история сокращения со ссылкой назад на
  /config/shortcuts), страница чата
  (`pages/app/chat.test.tsx` — деталь открытого чата перезагружается по событию
  общего канала, событие в нити открытого чата тоже перезагружает его,
  сообщение в другом чате открытый не трогает, polling'а по
  таймеру в странице нет, нить видна у сообщения свёрнутой по своему
  заголовку, раскрытая нить показывает свои сообщения и поле ввода, начало
  нити от сообщения уходит в `/messages/:id/thread`, вложенная нить
  начинается от сообщения внутри раскрытой нити, отправка в родителя — в
  `/messages/:id/to-parent`, клик по ссылке «из нити» раскрывает нить у
  сообщения-источника, на странице сессии ссылки на Changes нет, у сообщения
  со скрытой частью ссылка «скрытое» есть и по
   клику текст разворачивается, у сообщения без скрытой части ссылки нет, действие
   «↩ ответить» шлёт `POST /chats/:id/messages` с `parent_id` на источник,
   «назад» из открытого чата ведёт к списку `/chat`), страница изменений
  (`pages/app/changes.test.tsx` — «Изменений нет» при чистом репо, дифф против
  дефолтной ветки показывается, коммитить/пушить на странице нельзя), справка
  (`pages/app/config-help.test.tsx` — пункт Help в меню Config, пункт Shortcuts
  в меню Config, наборов агентов в интерфейсе нет (в меню Teams и Agents),
  диаграмма состава команды, ERP-диаграмма связей конфига, описание всего
  конфига, русский при
  первом открытии, переключатель en/ru с сохранением выбора, страница не ждёт
  данных). Запуск: `npm test`.
- Сборка: `npm run build` (tsc --noEmit + vite build) без ошибок.
- Линт: `npm run lint` / `make front-lint` (ESLint 10, `eslint.config.js`:
  рекомендованные JS/TS, `react-hooks/rules-of-hooks` — ошибка,
  `exhaustive-deps` и `any` — предупреждения) без ошибок; типы —
  `npm run typecheck` / `make front-typecheck`. i18n: `i18n/keys.test.ts`
  проверяет, что каждый `t('…')` есть в en и ru.
- Компоненты: `stories/` — у каждого экранного/переиспользуемого компонента
  есть `*.stories.tsx`; Storybook строится без ошибок (`npm run build-storybook`).
- Стенд: `curl http://dev.localhost/` возвращает собранный `dist/index.html`;
  ядро (`api.localhost`) отвечает с CORS для `Origin: http://dev.localhost`.
- Критерий готовности: фреймворк компилируется, тесты проходят, станции
  показываются с держателями, гостями и описаниями, сессии открываются по
  проекту, персонал показывается,
  есть логин-ссылка.

## Dependencies
- Ядро aga (`main/`) — REST API + `/auth/*`.
- npm-пакеты: react, axios, centrifuge, mobx, mobx-model-ui, react-router-dom,
  tailwind, shadcn/ui (clsx, tailwind-merge, class-variance-authority,
  @radix-ui/react-slot, @radix-ui/react-dialog, tailwindcss-animate),
  storybook, vitest.
- nginx (образ), стенд — `infra/k8s/`.