//! Агент-рантайм: режим `aga agent` — отдельный процесс того же бинаря.
//!
//! Чат (HTTP-сервер `aga`) про агентов ничего не знает: он пишет сообщения
//! в БД и публикует события в Centrifugo. Этот процесс подписан на общий канал
//! и обслуживает пользователей, к которым привязаны агенты (`agents.user_id`,
//! у пользователя не больше одного агента): агент отвечает от имени своего
//! пользователя X.
//!
//! Триггеры (в любом чате, куда X может писать — `access::can_write`: агент
//! наследует права пользователя; выключенный агент не отвечает, бот — только
//! членам своих команд, `access::agent_answers`):
//! - чужое сообщение упоминает `@X` — X спрашивают;
//! - любое чужое сообщение в нити, которую начал X;
//! - ответ (`parent_id`) на вопрос агента (`ask_human`) — от любого участника.
//!
//! Свои сообщения X и шаги работы (`kind='step'`) не триггерят. Одно сообщение
//! может запустить нескольких агентов. Переписки ограничены глубиной нитей
//! (`AGA_MAX_THREAD_DEPTH`) и числом сообщений в нити
//! (`AGA_MAX_THREAD_MESSAGES`), см. `chat::max_chat_level`/`max_thread_messages`.
//!
//! Ход работы публикуется в чат: шаг — команда в теле, вывод в скрытой части,
//! вызов JSON-ом (`messages.tool_call`), по нему контекст (`context.rs`)
//! восстанавливает прошлые вызовы агента.
//!
//! Станции: агент к станции не привязан. Агент-админ работает на любой
//! станции от root и выдаёт обычным агентам доступ к папкам; обычный агент
//! выполняет команды на станции из вызова только в выданных ему папках от
//! пользователя станции `aga`.
//!
//! Параллелизм: события диспатчатся асинхронно (spawn), запуск агента
//! ограничивается семафором общего параллелизма; один и тот же агент —
//! строго последовательно (FIFO-мьютекс на пользователя агента),
//! разные агенты работают параллельно.
//!
//! Centrifugo — обязательная зависимость агентов: нет подписки — нет реакций
//! (чат при этом работает). Внутренней fallback-шины нет намеренно: один
//! источник событий проще.
//!
//! # Модель параллелизма рантайма
//!
//! События Centrifugo диспатчатся асинхронно (`tokio::spawn`), SSE-стрим не
//! блокируется запусками. Слои сериализации: FIFO-мьютекс на пару
//! «пользователь+агент», затем семафор общего параллелизма
//! (`MAX_CONCURRENT_AGENT_RUNS` = 4) — порядок важен: запуск, ждущий занятого
//! агента, слот не держит (иначе сообщения одному занятому агенту занимали бы
//! все слоты); мьютекс пары «пользователь+агент» — один агент никогда не
//! работает в двух экземплярах, сколько бы раз его ни вызвали; разные агенты
//! работают параллельно — и LLM-шаги, и команды, в том числе агент-админ и
//! обычные агенты на одной станции (общих мьютексов станции нет). Дедуп:
//! повторная доставка того же `message_id` не запускает агента
//! (`RuntimeState::seen`; помнит id не старше 10 000 от отметки — память не
//! растёт). Живость процесса — heartbeat-файл (env `AGA_HEARTBEAT_FILE`,
//! `/tmp/aga-agent.alive`, обновляется раз в 10 с; liveness-проба k8s смотрит
//! на его mtime); у HTTP-сервера — `GET /healthz`. Worktree-изоляции нет
//! намеренно: другая работа — другая станция или другая выданная папка.
//!
//! # Агент-рантайм — отдельный процесс (`aga agent`), не HTTP-путь
//!
//! Сервер чата про агентов не знает. Агент привязан к пользователю чата X
//! (`agents.user_id`) и обслуживает его: отвечает от имени X
//! (`messages.origin='agent'` — служебная пометка, агентам не видна). Рантайм
//! подписан на общий канал (`common`: туда публикуется каждое сообщение любого
//! чата и нити; серверная подписка из `subscriber_jwt`; без агентов слушать
//! нечего — выключенные считаются, иначе после включения догрузка подняла бы
//! накопившееся). Триггеры — в любом чате, куда X может писать
//! (`access::can_write`: агент наследует права пользователя — в чат проекта
//! чужой команды агент не пишет), и только если агент включён. Агент бота
//! отвечает лишь тем, с кем бот состоит в одной команде, — во всех триггерах:
//!
//! - чужое сообщение упоминает `@X` (`chat::mentioned_names`; имя агента
//!   триггером не является — только имя пользователя);
//! - любое чужое сообщение в нити, которую начал X (`chats.created_by_id`);
//! - ответ (`parent_id`) на pending-вопрос агента в том же чате — от любого
//!   участника (`route_answer`): продолжает агент автора сообщения-вопроса;
//!   запрос закрывается, продолжение — от имени X. Агент выключен или писать
//!   в чат X больше не может — запрос остаётся открытым. Своё сообщение X
//!   своего агента не вызывает; шаги (`kind='step'`) не вызывают никого; одно
//!   сообщение может вызвать нескольких агентов (каждый отвечает от своего
//!   пользователя). Сообщения агентов вызывают других агентов так же, как
//!   сообщения людей, — переписки ограничены лимитами нитей (глубина и число
//!   сообщений); в корневом чате лимита нет. Инструмент `start_thread`
//!   (нативный режим) начинает нить от сообщения-триггера от имени X — дальше
//!   ответы в ней снова вызывают агента. Centrifugo — обязательная
//!   зависимость: без него агенты молчат (чат работает). Предохранитель от
//!   пинг-понга агентов (в том числе в корневом чате, где лимитов нитей нет):
//!   после `AGA_MAX_AGENT_CHAIN` (20) сообщений агентов подряд без реплики
//!   человека следующее агентское никого не вызывает
//!   (`ChatStore::agent_streak`, `chat::max_agent_chain`); сообщение человека
//!   сбрасывает счёт.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use futures_util::{FutureExt, StreamExt};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::Semaphore;

use crate::centrifuge::{parse_sse_event, CentrifugeClient};
use crate::chat::{mentioned_names, ChatStore, KIND_STEP};
use crate::cluster::Cluster;
use crate::config::{Config, RoleConfig};
use crate::llm::LlmClient;
use crate::platform::{AgentDef, PlatformStore};
use crate::trace::TraceStore;

mod apps;
mod external;
mod job;
mod stations;
#[cfg(test)]
mod tests;

/// Пауза перед переподключением к Centrifugo после обрыва (сек).
const RECONNECT_SECS: u64 = 2;
/// Пауза, когда слушать нечего (ни одного привязанного агента) — перепроверка
/// настроек дешевле, чем соединение с пустым списком каналов (сек).
const IDLE_WAIT_SECS: u64 = 10;
/// Максимум одновременно работающих агентов (LLM+exec) в процессе.
const MAX_CONCURRENT_AGENT_RUNS: usize = 4;
/// Как часто живая подписка прерывается на переподключение: после него рантайм
/// догружает пропущенное (`catch_up`), сек.
const CHANNELS_REFRESH_SECS: u64 = 30;
/// Сколько пропущенных сообщений догружать за одно переподключение.
const CATCH_UP_LIMIT: i64 = 500;
/// Сколько id ниже отметки помнить для защиты от redelivery: множество
/// принятых сообщений иначе росло бы всё время жизни процесса.
const SEEN_WINDOW: i64 = 10_000;
/// Как часто агент-рантайм обновляет heartbeat-файл (liveness-проба k8s).
const HEARTBEAT_SECS: u64 = 10;

/// Собрать конфиг агента: промпт = правила + данные агенту скиллы
/// (единственное содержимое каталога); MCP-серверы — из каталога по именам;
/// LLM — выбранное подключение (url и ключ), без подключения — дефолтная LLM. От проекта и
/// чата конфиг не зависит: агент одинаков всюду, где отвечает.
pub async fn resolve_agent(
    store: &PlatformStore,
    agent: &AgentDef,
) -> Result<RoleConfig, sqlx::Error> {
    Ok(RoleConfig {
        prompt: store.agent_prompt(agent).await?,
        max_iterations: agent.max_iterations,
        llm: store.llm_config_for(agent).await?,
        mcp_servers: store.mcp_servers_by_names(&agent.mcp).await?,
    })
}

/// Сериализующий мьютекс запуска/станции, доступный из нескольких задач.
type RunLock = Arc<AsyncMutex<()>>;

/// Общие структуры диспетчера: локи сериализации и множество уже принятых
/// сообщений (защита от redelivery Centrifugo).
#[derive(Default)]
struct RuntimeState {
    /// FIFO на пользователя агента (агент у пользователя один): один агент
    /// никогда не работает в двух экземплярах, сколько бы раз его ни позвали.
    agent_locks: StdMutex<HashMap<i64, RunLock>>,
    /// message_id уже принятых событий — повторная доставка не запускает агента.
    seen: StdMutex<HashSet<i64>>,
    /// Наибольший id сообщения, которое рантайм уже принял (из события или
    /// догрузки). Подписка Centrifugo без истории: всё, что опубликовано, пока
    /// стрим не подключён (плановое переподключение, рестарт Centrifugo),
    /// иначе терялось бы — после подключения рантайм догружает id новее отметки.
    watermark: StdMutex<i64>,
}

impl RuntimeState {
    fn agent_lock(&self, key: i64) -> RunLock {
        let mut map = self.agent_locks.lock().unwrap();
        Arc::clone(
            map.entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    /// true — сообщение принято впервые; false — redelivery, пропустить.
    /// Помнятся только id не старше `SEEN_WINDOW` от отметки: старее Centrifugo
    /// не передоставляет, а догрузка берёт только новее отметки.
    fn mark_seen(&self, message_id: i64) -> bool {
        let mut watermark = self.watermark.lock().unwrap();
        *watermark = (*watermark).max(message_id);
        let mut seen = self.seen.lock().unwrap();
        let fresh = seen.insert(message_id);
        if seen.len() as i64 > 2 * SEEN_WINDOW {
            let floor = *watermark - SEEN_WINDOW;
            seen.retain(|id| *id > floor);
        }
        fresh
    }

    fn watermark(&self) -> i64 {
        *self.watermark.lock().unwrap()
    }
}

/// Задача агента, размеченная роутером: кто отвечает и откуда контекст.
/// Станцию задача не несёт — агент выбирает её сам в каждом вызове.
struct Job {
    chat_id: i64,
    /// Пользователь, которого обслуживает агент: ответ — от его имени.
    author_id: i64,
    agent: AgentDef,
    /// Сообщение, на которое отвечает агент (последнее в контексте).
    trigger_id: i64,
}

/// Хранилища, с которыми работает рантайм, — те же, что у HTTP-сервера.
pub struct Stores {
    pub platform: PlatformStore,
    pub trace: TraceStore,
    pub chat: ChatStore,
    /// Репозитории проектов в ядре.
    pub git: crate::git_host::GitHost,
}

#[derive(Clone)]
pub struct AgentRuntime {
    llm_client: LlmClient,
    platform: PlatformStore,
    trace_store: TraceStore,
    chat_store: ChatStore,
    cluster: Cluster,
    centrifuge: CentrifugeClient,
    state: Arc<RuntimeState>,
    permits: Arc<Semaphore>,
    /// Адрес ядра для станций (`AGA_STATION_CORE_URL`); None — доступа
    /// команд к git ядра нет.
    station_core_url: Option<String>,
    /// Зона публикаций приложений (`AGA_APPS_URL`).
    apps_zone: crate::apps::Zone,
    git: crate::git_host::GitHost,
}

impl AgentRuntime {
    pub fn new(
        llm_client: LlmClient,
        stores: Stores,
        cluster: Cluster,
        centrifuge: CentrifugeClient,
        apps_zone: crate::apps::Zone,
    ) -> Self {
        Self {
            llm_client,
            platform: stores.platform,
            trace_store: stores.trace,
            chat_store: stores.chat,
            cluster,
            centrifuge,
            state: Arc::new(RuntimeState::default()),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_AGENT_RUNS)),
            station_core_url: None,
            apps_zone,
            git: stores.git,
        }
    }

    /// Другой предел одновременных запусков (тесты).
    #[cfg(test)]
    fn with_max_concurrent_runs(mut self, runs: usize) -> Self {
        self.permits = Arc::new(Semaphore::new(runs));
        self
    }

    /// Каналы для подписки: общий канал (туда публикуется каждое сообщение
    /// любого чата и нити — упоминание `@X` может прийти откуда угодно). Нет ни
    /// одного агента — слушать нечего. Выключенные агенты считаются: иначе
    /// после включения догрузка подняла бы всё, что накопилось с простоя.
    pub async fn listen_channels(&self) -> Result<Vec<String>, sqlx::Error> {
        if !self.platform.has_agents().await? {
            return Ok(Vec::new());
        }
        Ok(vec![self.centrifuge.channel()])
    }

    /// Главный цикл процесса: подписка на Centrifugo, разбор событий,
    /// переподключение при обрыве. Есть ли агенты, проверяется перед каждым
    /// подключением — первый подхватывается без рестарта.
    pub async fn run(&self) {
        self.mark_start().await;
        // Прогоны прошлого процесса оборвались вместе с ним.
        if let Err(e) = self.trace_store.clear_agent_runs().await {
            tracing::warn!("agent runtime: старые отметки о прогонах не сняты: {e}");
        }
        loop {
            let channels = self.listen_channels().await.unwrap_or_default();
            if channels.is_empty() {
                tokio::time::sleep(std::time::Duration::from_secs(IDLE_WAIT_SECS)).await;
                continue;
            }
            match self.session(&channels).await {
                Ok(()) => tracing::info!("agent runtime: подписка завершена, переподключение"),
                Err(e) => tracing::warn!("agent runtime: ошибка подписки: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(RECONNECT_SECS)).await;
        }
    }

    /// Одна подписка: SSE-стрим Centrifugo с серверными подписками из токена.
    /// События только диспатчатся — запуски агентов идут в отдельных задачах,
    /// медленный агент не блокирует чтение стрима и другие каналы.
    /// Раз в `CHANNELS_REFRESH_SECS` стрим прерывается на переподключение: оно
    /// догружает то, что до стрима не дошло.
    async fn session(
        &self,
        channels: &[String],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let token = self.centrifuge.subscriber_jwt(channels)?;
        let response = self.centrifuge.sse_stream(&token).await?;
        // Стрим подключён — теперь догружаем то, что опубликовано без нас:
        // новые события уже придут в стрим, дубли отсечёт `seen`.
        self.catch_up().await;
        let mut stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::new();
        let mut refresh = tokio::time::interval_at(
            tokio::time::Instant::now() + std::time::Duration::from_secs(CHANNELS_REFRESH_SECS),
            std::time::Duration::from_secs(CHANNELS_REFRESH_SECS),
        );
        refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = refresh.tick() => return Ok(()), // плановое переподключение
                chunk = stream.next() => {
                    let Some(chunk) = chunk else { return Ok(()) };
                    buffer.extend_from_slice(&chunk?);
                    // Кадры SSE разделены пустой строкой; комментарий-пин — не событие.
                    while let Some(pos) = find_frame_end(&buffer) {
                        let frame = String::from_utf8_lossy(&buffer[..pos]).to_string();
                        buffer.drain(..pos + 2);
                        if let Some((_channel, data)) = parse_sse_event(&frame) {
                            self.on_event(&data).await;
                        }
                    }
                }
            }
        }
    }

    async fn on_event(&self, data: &Value) {
        if data["type"] != "message" {
            return; // lifecycle-события — дело веба, агентов они не касаются
        }
        let Some(message_id) = data["message_id"].as_i64() else {
            return;
        };
        self.accept(message_id);
    }

    /// Принять сообщение к обработке: повторно принятое (redelivery Centrifugo
    /// или догрузка того же id) пропускается.
    fn accept(&self, message_id: i64) {
        if !self.state.mark_seen(message_id) {
            return; // запуск уже идёт или прошёл
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            runtime.handle_message(message_id).await;
        });
    }

    /// Отметка старта: сообщения до запуска процесса не догружаются — после
    /// простоя рантайм не отвечает на старое.
    pub async fn mark_start(&self) {
        if let Ok(max_id) = self.chat_store.max_message_id().await {
            let mut watermark = self.state.watermark.lock().unwrap();
            *watermark = (*watermark).max(max_id);
        }
    }

    /// Догрузка сообщений, опубликованных, пока стрим не был подключён: всё
    /// новее отметки идёт тем же путём, что и события Centrifugo.
    pub async fn catch_up(&self) {
        let after = self.state.watermark();
        match self
            .chat_store
            .message_ids_after(after, CATCH_UP_LIMIT)
            .await
        {
            Ok(ids) => {
                if !ids.is_empty() {
                    tracing::info!(
                        "agent runtime: догрузка {} пропущенных сообщений",
                        ids.len()
                    );
                }
                for id in ids {
                    self.accept(id);
                }
            }
            Err(e) => tracing::warn!("agent runtime: догрузка пропущенных не удалась: {e}"),
        }
    }

    /// Обработка события сообщения: найти агентов, которых оно вызывает, и
    /// запустить их параллельно; один агент сериализуется мьютексом своего
    /// пользователя, общий параллелизм — семафором.
    /// Порядок важен: сначала очередь агента, потом слот семафора — запуск,
    /// ждущий занятого агента, слот не держит (иначе несколько сообщений
    /// одному занятому агенту заняли бы все слоты и остановили остальных).
    /// Возвращает true, если хоть один агент отработал (ответ записан).
    pub async fn handle_message(&self, message_id: i64) -> bool {
        let jobs = self.route(message_id).await;
        let runs = jobs.iter().map(|job| async move {
            let lock = self.state.agent_lock(job.author_id);
            let _serial = lock.lock().await;
            let Ok(_permit) = self.permits.acquire().await else {
                return false;
            };
            self.run_job(job).await
        });
        futures_util::future::join_all(runs)
            .await
            .into_iter()
            .any(|ok| ok)
    }

    /// Разметка сообщения: каких агентов оно вызывает (см. триггеры в шапке
    /// модуля). Пусто — сообщение не для агентов.
    async fn route(&self, message_id: i64) -> Vec<Job> {
        let msg = match self.chat_store.get_message(message_id).await {
            Ok(Some(msg)) => msg,
            Ok(None) => return Vec::new(),
            Err(e) => {
                tracing::warn!("runtime: не удалось прочитать сообщение {message_id}: {e}");
                return Vec::new();
            }
        };
        if msg.kind == KIND_STEP {
            return Vec::new(); // шаги работы — лог, а не реплики
        }
        // Предохранитель от бесконечного пинг-понга агентов (и в корневом
        // чате, где лимитов нитей нет): после `AGA_MAX_AGENT_CHAIN` сообщений
        // агентов подряд следующее агентское никого не вызывает — нужен человек.
        if msg.origin == "agent" {
            let limit = crate::chat::max_agent_chain();
            let streak = self
                .chat_store
                .agent_streak(msg.chat_id, msg.id, limit + 1)
                .await
                .unwrap_or(0);
            if streak > limit {
                tracing::warn!(
                    "runtime: в чате {} {streak} сообщений агентов подряд (предел {limit}) — \
                     сообщение {} агентов не вызывает",
                    msg.chat_id,
                    msg.id
                );
                return Vec::new();
            }
        }
        let mut jobs: Vec<Job> = Vec::new();
        if let Some(parent) = msg.parent_id {
            if let Some(answer) = self.route_answer(&msg, parent).await {
                jobs.push(answer);
            }
        }
        // Кого спрашивают: упомянутые пользователи с привязанным агентом.
        let mut asked: Vec<i64> = Vec::new();
        let text = format!("{} {}", msg.title.clone().unwrap_or_default(), msg.body);
        for name in mentioned_names(&text) {
            if let Ok(Some(user)) = self.chat_store.find_user_by_name(&name).await {
                asked.push(user.id);
            }
        }
        // Нить, начатая пользователем X, — X реагирует на каждое сообщение в ней.
        if let Ok(Some(chat)) = self.chat_store.get_chat(msg.chat_id).await {
            if chat.start_message_id.is_some() {
                asked.push(chat.created_by_id);
            }
        }
        for user_id in asked {
            if user_id == msg.author_id || jobs.iter().any(|j| j.author_id == user_id) {
                continue; // своё сообщение не вызывает своего агента; один запуск на агента
            }
            if let Some(agent) = self
                .answering_agent(user_id, msg.chat_id, msg.author_id)
                .await
            {
                jobs.push(Job {
                    chat_id: msg.chat_id,
                    author_id: user_id,
                    agent,
                    trigger_id: msg.id,
                });
            }
        }
        jobs
    }

    /// Агент пользователя, который ответит автору `asker` в этом чате: он
    /// есть, включён, пользователь может писать в чат (агент наследует его
    /// права), а бот — ещё и в одной команде с `asker`.
    async fn answering_agent(&self, user_id: i64, chat_id: i64, asker: i64) -> Option<AgentDef> {
        let agent = self.platform.agent_for_user(user_id).await.ok()??;
        crate::access::agent_answers(&self.chat_store, &self.platform, chat_id, &agent, asker)
            .await
            .then_some(agent)
    }

    /// Сообщение — ответ на вопрос агента (parent указывает на сообщение-вопрос
    /// pending-запроса этого же чата)? Запрос закрывается, продолжается агент,
    /// задавший вопрос (агент автора сообщения-вопроса); отвечать может любой
    /// участник (боту — член его команды). Агент выключен, писать в чат больше не
    /// может или автору не отвечает — запрос остаётся открытым.
    async fn route_answer(&self, msg: &crate::chat::Message, parent: i64) -> Option<Job> {
        let Ok(Some(req)) = self.trace_store.pending_for_question_message(parent).await else {
            return None;
        };
        if req.chat_id != msg.chat_id {
            return None;
        }
        let question = self.chat_store.get_message(parent).await.ok()??;
        let agent = self
            .answering_agent(question.author_id, msg.chat_id, msg.author_id)
            .await?;
        let Ok(true) = self
            .trace_store
            .answer_human_request(&req.id, &msg.body)
            .await
        else {
            return None; // гонка: запрос уже закрыт другим ответом
        };
        let _ = self
            .trace_store
            .complete_task(&req.task_id, "answered")
            .await;
        Some(Job {
            chat_id: msg.chat_id,
            // Ответ агента — от его имени (связанного пользователя), реплику
            // мог написать любой участник.
            author_id: question.author_id,
            agent,
            trigger_id: msg.id,
        })
    }

    /// Прогон с отметкой «работает»: она стоит, пока агент занят, и снимается
    /// при любом исходе, даже при панике, — иначе чат показывал бы работу вечно.
    async fn run_job(&self, job: &Job) -> bool {
        let run = self
            .trace_store
            .start_agent_run(job.chat_id, job.author_id)
            .await;
        self.publish_activity("agent_started", job.chat_id).await;
        let result = std::panic::AssertUnwindSafe(self.perform_job(job))
            .catch_unwind()
            .await;
        match run {
            Ok(id) => {
                if let Err(e) = self.trace_store.finish_agent_run(id).await {
                    tracing::warn!("runtime: отметка о прогоне не снята: {e}");
                }
            }
            Err(e) => tracing::warn!("runtime: отметка о прогоне не поставлена: {e}"),
        }
        self.publish_activity("agent_finished", job.chat_id).await;
        result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    /// Имя пользователя; не прочиталось — `#id`.
    async fn user_name(&self, id: i64) -> String {
        let name = self.chat_store.user_name(id).await;
        name.unwrap_or_else(|_| format!("#{id}"))
    }

    /// Имя проекта; не прочиталось — `#id`.
    async fn project_name(&self, id: i64) -> String {
        match self.platform.get_project(id).await {
            Ok(Some(project)) => project.name,
            _ => format!("#{id}"),
        }
    }

    /// Событие о начале или конце прогона: веб перечитывает чат и список.
    async fn publish_activity(&self, action: &str, chat_id: i64) {
        self.centrifuge
            .publish(
                &self.centrifuge.channel(),
                crate::centrifuge::lifecycle_payload(action, chat_id),
            )
            .await;
    }

    /// Адрес ядра, как его видят станции: с ним команды агента получают
    /// доступ к git проектов в ядре (`AGA_STATION_CORE_URL`).
    pub fn with_station_core_url(mut self, url: Option<String>) -> Self {
        self.station_core_url = url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());
        self
    }
}

/// Точка входа режима `aga agent`: конфиг, БД, подписка. SSO/JWKS не нужны —
/// процесс серверный, HTTP не раздаёт.
pub async fn agent_main(db_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let config_path =
        std::env::var("AGA_CONFIG_PATH").unwrap_or_else(|_| "./config/roles.yaml".to_string());
    let config = Config::load(&config_path)?;
    // Centrifugo — обязательная зависимость агент-процесса: единственный
    // источник событий. Без него запуск бессмысленен.
    let Some(centrifuge_cfg) = config.centrifuge.as_ref() else {
        return Err(
            "aga agent требует настроенного Centrifugo (блок `centrifuge:` в конфиге)".into(),
        );
    };
    let centrifuge = CentrifugeClient::from_config(centrifuge_cfg);
    let platform = PlatformStore::new(db_path).await?;
    let trace_store = TraceStore::new(db_path).await?;
    let chat_store = ChatStore::new(db_path).await?;
    let cluster = Cluster::from_env();
    // Прогоны прошлого процесса (падение, рестарт пода) не продолжатся —
    // отмечаем их прерванными, а не `running` навсегда.
    match trace_store.interrupt_running_tasks().await {
        Ok(0) => {}
        Ok(n) => tracing::warn!("aga agent: {n} задач прошлого запуска отмечены interrupted"),
        Err(e) => tracing::warn!("aga agent: не удалось отметить прерванные задачи: {e}"),
    }
    // Доступы команд прошлого процесса к ядру отзываются: эти команды уже
    // не идут.
    if let Err(e) = chat_store.revoke_all_station_tokens().await {
        tracing::warn!("aga agent: доступы прошлых команд не отозваны: {e}");
    }
    tokio::spawn(heartbeat_loop(heartbeat_path()));
    let runtime = AgentRuntime::new(
        LlmClient::new(),
        Stores {
            platform,
            trace: trace_store,
            chat: chat_store,
            git: crate::git_host::GitHost::from_env(db_path),
        },
        cluster,
        centrifuge,
        crate::apps::Zone::from_env()?,
    )
    .with_station_core_url(std::env::var("AGA_STATION_CORE_URL").ok());
    tracing::info!("aga agent: рантайм запущен, HTTP-сервер не поднят");
    runtime.run().await;
    Ok(())
}

/// Heartbeat-файл агент-рантайма: env `AGA_HEARTBEAT_FILE`
/// (`/tmp/aga-agent.alive` по умолчанию).
fn heartbeat_path() -> std::path::PathBuf {
    std::env::var("AGA_HEARTBEAT_FILE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/tmp/aga-agent.alive".to_string())
        .into()
}

/// HTTP у рантайма нет — liveness-проба k8s смотрит на свежесть mtime
/// heartbeat-файла, который процесс переписывает каждые `HEARTBEAT_SECS`.
async fn heartbeat_loop(path: std::path::PathBuf) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(HEARTBEAT_SECS));
    loop {
        ticker.tick().await;
        if let Err(e) = tokio::fs::write(&path, chrono::Utc::now().to_rfc3339()).await {
            tracing::warn!("aga agent: heartbeat {} не записан: {e}", path.display());
        }
    }
}

/// Позиция разделителя кадров SSE (пустая строка `\n\n`), либо None.
fn find_frame_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(2).position(|w| w == b"\n\n")
}
