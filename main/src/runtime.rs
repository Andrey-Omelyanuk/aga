//! Агент-рантайм: режим `aga agent` — отдельный процесс того же бинаря.
//!
//! Чат (HTTP-сервер `aga`) про агентов ничего не знает: он пишет сообщения
//! в БД и публикует события в Centrifugo. Этот процесс подписан на общий канал
//! и обслуживает пользователей, к которым привязаны агенты (`agents.user_id`,
//! у пользователя не больше одного агента): агент отвечает от имени своего
//! пользователя X.
//!
//! Триггеры (в любом чате, куда X может писать — `access::can_write`: агент
//! наследует права пользователя; выключенный агент не отвечает):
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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use futures_util::{FutureExt, StreamExt};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::Semaphore;

use crate::agent::{Agent, AgentOutcome, Step, ThreadStarter};
use crate::centrifuge::{parse_sse_event, CentrifugeClient};
use crate::chat::{mentioned_names, ChatStore, StationError, Workstation, KIND_STEP};
use crate::cluster::Cluster;
use crate::config::{Config, RoleConfig};
use crate::llm::LlmClient;
use crate::scope::CoreAccess;
use crate::trace::{AgentDef, TraceStore};
use crate::workstation::{executor_for_workstation, BoxFuture, Placement, Stations};

/// Пауза перед переподключением к Centrifugo после обрыва (сек).
const RECONNECT_SECS: u64 = 2;
/// Пауза, когда слушать нечего (ни одного привязанного агента) — перепроверка
/// настроек дешевле, чем соединение с пустым списком каналов (сек).
const IDLE_WAIT_SECS: u64 = 10;
/// Максимум одновременно работающих агентов (LLM+exec) в процессе.
const MAX_CONCURRENT_AGENT_RUNS: usize = 4;
/// Как часто живая подписка прерывается на переподключение, чтобы перечитать
/// каналы (новая сессия/привязка подхватывается без рестарта), сек.
const CHANNELS_REFRESH_SECS: u64 = 30;
/// Сколько пропущенных сообщений догружать за одно переподключение.
const CATCH_UP_LIMIT: i64 = 500;
/// Сколько id ниже отметки помнить для защиты от redelivery: множество
/// принятых сообщений иначе росло бы всё время жизни процесса.
const SEEN_WINDOW: i64 = 10_000;
/// Как часто агент-рантайм обновляет heartbeat-файл (liveness-проба k8s).
const HEARTBEAT_SECS: u64 = 10;

/// Собрать конфиг агента: промпт = правила + данные агенту скиллы
/// (единственное содержимое каталога), инструменты — отдельный список
/// без версий; MCP-серверы — из каталога по именам; LLM — выбранное
/// подключение (url и ключ), без подключения — дефолтная LLM. От проекта и
/// чата конфиг не зависит: агент одинаков всюду, где отвечает.
pub async fn resolve_agent(
    store: &TraceStore,
    agent: &AgentDef,
) -> Result<RoleConfig, sqlx::Error> {
    Ok(RoleConfig {
        prompt: store.agent_prompt(agent).await?,
        tools: agent.tools.clone(),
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

#[derive(Clone)]
pub struct AgentRuntime {
    llm_client: LlmClient,
    trace_store: TraceStore,
    chat_store: ChatStore,
    cluster: Cluster,
    centrifuge: CentrifugeClient,
    state: Arc<RuntimeState>,
    permits: Arc<Semaphore>,
    /// Адрес ядра для станций (`AGA_STATION_CORE_URL`); None — доступа
    /// команд к git ядра нет.
    station_core_url: Option<String>,
}

impl AgentRuntime {
    pub fn new(
        llm_client: LlmClient,
        trace_store: TraceStore,
        chat_store: ChatStore,
        cluster: Cluster,
        centrifuge: CentrifugeClient,
    ) -> Self {
        Self {
            llm_client,
            trace_store,
            chat_store,
            cluster,
            centrifuge,
            state: Arc::new(RuntimeState::default()),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_AGENT_RUNS)),
            station_core_url: None,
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
        if !self.trace_store.has_agents().await? {
            return Ok(Vec::new());
        }
        Ok(vec![self.centrifuge.channel()])
    }

    /// Главный цикл процесса: подписка на Centrifugo, разбор событий,
    /// переподключение при обрыве. Привязки перечитываются при каждом
    /// переподключении — новая привязка подхватывается без рестарта.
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
    /// Раз в `CHANNELS_REFRESH_SECS` стрим прерывается на переподключение, чтобы
    /// перечитать каналы: новые/закрытые сессии и привязки подхватываются без
    /// рестарта процесса (на живом соединении серверные подписки не меняются).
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
            runtime.dispatch(message_id).await;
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

    /// Путь события из Centrifugo.
    async fn dispatch(&self, message_id: i64) {
        self.handle_message(message_id).await;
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
            if let Some(agent) = self.answering_agent(user_id, msg.chat_id).await {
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

    /// Агент пользователя, который ответит в этом чате: он есть, включён, и
    /// пользователь может писать в чат (агент наследует его права — в чат
    /// проекта чужой команды или в общий чат, где пользователь не участник,
    /// агент не пишет).
    async fn answering_agent(&self, user_id: i64, chat_id: i64) -> Option<AgentDef> {
        let agent = self.trace_store.agent_for_user(user_id).await.ok()??;
        if !agent.enabled {
            return None;
        }
        crate::access::can_write(&self.chat_store, &self.trace_store, chat_id, user_id)
            .await
            .then_some(agent)
    }

    /// Сообщение — ответ на вопрос агента (parent указывает на сообщение-вопрос
    /// pending-запроса этого же чата)? Запрос закрывается, продолжается агент,
    /// задавший вопрос (агент автора сообщения-вопроса); отвечать может любой
    /// участник. Агент выключен или писать в чат больше не может — запрос
    /// остаётся открытым.
    async fn route_answer(&self, msg: &crate::chat::Message, parent: i64) -> Option<Job> {
        let Ok(Some(req)) = self.trace_store.pending_for_question_message(parent).await else {
            return None;
        };
        if req.chat_id != msg.chat_id {
            return None;
        }
        let question = self.chat_store.get_message(parent).await.ok()??;
        let agent = self
            .answering_agent(question.author_id, msg.chat_id)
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

    /// Событие о начале или конце прогона: веб перечитывает чат и список.
    async fn publish_activity(&self, action: &str, chat_id: i64) {
        self.centrifuge
            .publish(
                &self.centrifuge.channel(),
                crate::centrifuge::lifecycle_payload(action, chat_id),
            )
            .await;
    }

    /// Запуск цикла агента по размеченной задаче и ответ в чат от имени автора.
    async fn perform_job(&self, job: &Job) -> bool {
        let role_config = match resolve_agent(&self.trace_store, &job.agent).await {
            Ok(config) => config,
            Err(e) => {
                tracing::error!("runtime: агент {} не собран: {e}", job.agent.id);
                return false;
            }
        };
        let user_name = match self.chat_store.get_user(job.author_id).await {
            Ok(Some(user)) => user.name,
            _ => format!("#{}", job.author_id),
        };

        let native = role_config.llm.native_tools;
        let context = match crate::context::build_context(
            &self.chat_store,
            job.chat_id,
            job.author_id,
            job.trigger_id,
            native,
        )
        .await
        {
            Ok(context) => context,
            Err(e) => {
                tracing::error!("runtime: не собрать контекст чата {}: {e}", job.chat_id);
                return false;
            }
        };

        let runner = Agent::with_stations(
            role_config,
            // Разговор для провайдера LLM — агент этого пользователя в чате.
            self.llm_client
                .clone()
                .for_session(&format!("aga-{}-{}", job.chat_id, job.author_id)),
            self.trace_store.clone(),
            Arc::new(self.stations_for(job.author_id, job.chat_id, job.agent.is_admin)),
        )
        .with_thread_starter(self.thread_starter(job))
        .with_chat_name(&user_name)
        .with_note(self.project_note(job.chat_id).await)
        .with_keep_going(self.keep_going(job.author_id));

        let _ = self
            .chat_store
            .ensure_participant(job.chat_id, job.author_id)
            .await;

        // Ход работы: каждый шаг публикуем в чат — вызов инструмента шагом
        // (`kind='step'`: команда в теле, вывод в скрытой части — обрезанный,
        // полный в трассе; вызов JSON-ом), пояснение модели — обычным
        // сообщением. Шаги никого не вызывают. Постер живёт, пока работает
        // прогон: канал закроется вместе с отправителем по выходе из run().
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Step>();
        let chat_store = self.chat_store.clone();
        let centrifuge = self.centrifuge.clone();
        let (chat_id, author_id) = (job.chat_id, job.author_id);
        let poster = tokio::spawn(async move {
            while let Some(step) = rx.recv().await {
                let sent = match &step.tool_call {
                    Some(call) => {
                        chat_store
                            .send_step(
                                chat_id,
                                author_id,
                                &step.body,
                                &truncate_output(&step.hidden),
                                &call.to_string(),
                                "agent",
                            )
                            .await
                    }
                    None => {
                        chat_store
                            .send_message_with_origin(
                                chat_id, author_id, &step.body, "", None, None, "agent",
                            )
                            .await
                    }
                };
                if let Ok(Some(step)) = sent {
                    centrifuge
                        .publish_message(chat_id, step.id, author_id)
                        .await;
                }
            }
        });

        let task_id = uuid::Uuid::new_v4().to_string();
        let text = match runner.run(&task_id, context, Some(tx)).await {
            Ok(AgentOutcome::Question {
                request_id,
                question,
            }) => {
                let _ = poster.await;
                // В чат — сам текст вопроса; ответ — «ответ на это сообщение».
                let Ok(Some(q)) = self
                    .chat_store
                    .send_message_with_origin(
                        job.chat_id,
                        job.author_id,
                        &question,
                        "",
                        None,
                        None,
                        "agent",
                    )
                    .await
                else {
                    return false;
                };
                let _ = self
                    .trace_store
                    .link_human_request_chat(&request_id, job.chat_id, q.id, &user_name)
                    .await;
                self.centrifuge
                    .publish_message(job.chat_id, q.id, job.author_id)
                    .await;
                return true;
            }
            // Пользователь деактивирован посреди работы: шаг доделан, ответа
            // в чат нет — писать он больше не может.
            Ok(AgentOutcome::Stopped) => {
                let _ = poster.await;
                return true;
            }
            Ok(AgentOutcome::Answer(text)) => text,
            Err(e) => {
                tracing::error!("runtime: агент {user_name} упал: {e}");
                // Задача не должна остаться `running` навсегда.
                let _ = self.trace_store.complete_task(&task_id, "failed").await;
                format!("Ошибка: {e}")
            }
        };
        // Шаги уже в чате — финальный ответ идёт после них.
        let _ = poster.await;

        let Ok(Some(reply)) = self
            .chat_store
            .send_message_with_origin(job.chat_id, job.author_id, &text, "", None, None, "agent")
            .await
        else {
            return false;
        };
        let _ = self
            .chat_store
            .add_artifact(reply.id, "result", Some("Ответ агента"), &text)
            .await;
        self.centrifuge
            .publish_message(job.chat_id, reply.id, job.author_id)
            .await;
        true
    }
}

impl AgentRuntime {
    /// Станции агента от имени пользователя `user_id`; сообщения о передаче и
    /// приглашении уходят в чат `chat_id`.
    /// Адрес ядра, как его видят станции: с ним команды агента получают
    /// доступ к git проектов в ядре (`AGA_STATION_CORE_URL`).
    pub fn with_station_core_url(mut self, url: Option<String>) -> Self {
        self.station_core_url = url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());
        self
    }

    /// Заметка агенту о проекте чата: где его git-репозиторий в ядре. Нет
    /// проекта, git или адреса ядра для станций — заметки нет.
    async fn project_note(&self, chat_id: i64) -> Option<String> {
        self.station_core_url.as_ref()?;
        let project_id = self.chat_store.project_id_for_chat(chat_id).await.ok()??;
        let project = self.trace_store.get_project(project_id).await.ok()??;
        if !project.has_git {
            return None;
        }
        Some(format!(
            "Проект этого чата — «{}». Его git-репозиторий хранит ядро: \
             $AGA_URL/git/{}.git — клонируй его на станцию (в /work/project), тяни и пушь \
             туда; в командах на станции AGA_URL и доступ к git ядра уже заданы.",
            project.name, project.id
        ))
    }

    fn stations_for(&self, user_id: i64, chat_id: i64, is_admin: bool) -> RuntimeStations {
        RuntimeStations {
            chat_store: self.chat_store.clone(),
            trace_store: self.trace_store.clone(),
            cluster: self.cluster.clone(),
            core_url: self.station_core_url.clone(),
            user_id,
            chat_id,
            is_admin,
        }
    }

    /// Перед каждым шагом: активен ли ещё пользователь агента. Деактивировали
    /// посреди работы — агент доделывает текущий шаг и новый не начинает.
    fn keep_going(&self, user_id: i64) -> crate::agent::KeepGoing {
        let chat_store = self.chat_store.clone();
        Arc::new(move || {
            let chat_store = chat_store.clone();
            Box::pin(async move { chat_store.is_active(user_id).await.unwrap_or(false) })
        })
    }

    /// Инструмент `start_thread` агента: нить от сообщения, на которое он
    /// отвечает, первым сообщением — от имени его пользователя. Ответы в нити
    /// вызовут агента снова (нить начата его пользователем).
    fn thread_starter(&self, job: &Job) -> ThreadStarter {
        let chat_store = self.chat_store.clone();
        let centrifuge = self.centrifuge.clone();
        let (chat_id, trigger_id, author_id) = (job.chat_id, job.trigger_id, job.author_id);
        Arc::new(move |title: String, message: String| {
            let chat_store = chat_store.clone();
            let centrifuge = centrifuge.clone();
            Box::pin(async move {
                match chat_store
                    .start_thread(chat_id, trigger_id, &title, &message, "", author_id)
                    .await
                {
                    Ok(Some((thread, first))) => {
                        centrifuge
                            .publish_message(chat_id, first.id, author_id)
                            .await;
                        centrifuge
                            .publish_message(thread.id, first.id, author_id)
                            .await;
                        Ok(format!(
                            "Нить «{title}» начата. Ответы в ней придут тебе отдельно — \
                             сейчас закончи текущий ответ."
                        ))
                    }
                    Ok(None) => Err(format!(
                        "нить не начата: чат закрыт или достигнута глубина нитей ({})",
                        crate::chat::max_chat_level()
                    )),
                    Err(e) => Err(e.to_string()),
                }
            })
        })
    }
}

/// Станции агента от имени обслуживаемого пользователя: папки доступа —
/// в модели чата, команды — `kubectl exec`/`docker exec` в под станции.
#[derive(Clone)]
struct RuntimeStations {
    chat_store: ChatStore,
    /// Проекты: их переменные и секреты — окружение станции.
    trace_store: TraceStore,
    cluster: Cluster,
    /// Адрес ядра, как его видят станции (`AGA_STATION_CORE_URL`): с ним
    /// команды агента получают доступ к git проектов в ядре.
    core_url: Option<String>,
    /// Пользователь, которого обслуживает агент: от его имени выдаются и
    /// отзываются папки станции.
    user_id: i64,
    /// Чат, где агент работает: по нему — проект для переменных и секретов.
    chat_id: i64,
    /// Агент-админ: root на любой станции и управление доступом к папкам.
    is_admin: bool,
}

/// Строковый аргумент инструмента (обрезанный, непустой).
fn str_arg<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// Имя станции для агентов и чата — `ws-<id>`: его принимает
/// `find_workstation`. Имя пода/контейнера (`Cluster::pod_name`) на dev-стенде
/// несёт префикс инстанса — агенту оно не говорит ничего.
fn station_handle(ws_id: i64) -> String {
    format!("ws-{ws_id}")
}

/// Строка станции в списке для агента: имя, состояние, описание и (обычному
/// агенту) выданные папки.
fn station_line(ws: &Workstation, folders: Option<&[String]>) -> String {
    let description = if ws.description.is_empty() {
        "—"
    } else {
        ws.description.as_str()
    };
    let folders = match folders {
        Some(list) if !list.is_empty() => format!("\n  папки: {}", list.join(", ")),
        _ => String::new(),
    };
    format!(
        "{} «{}» — {}\n  описание: {description}{folders}",
        station_handle(ws.id),
        ws.name,
        ws.state
    )
}

impl RuntimeStations {
    fn admin_only(&self) -> Result<(), String> {
        if self.is_admin {
            Ok(())
        } else {
            Err("это может делать только агент-админ".to_string())
        }
    }

    /// Записать окружение станции на сам под (без перезапуска).
    async fn write_env(&self, ws_id: i64, env: &[(String, String)]) -> Result<(), String> {
        let executor = executor_for_workstation(Some(ws_id), &self.cluster);
        let out = crate::agent::run_as(
            &executor,
            &crate::scope::station_env_command(env),
            crate::agent::RunAs::Root,
        )
        .await
        .map_err(|e| format!("окружение станции не записано: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "окружение станции не записано: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    }

    /// Перезапустить станцию с её окружением: процессы останавливаются,
    /// Docker станции поднимается заново, файлы и папки остаются. Ждёт конца
    /// перезапуска (до 90 с).
    async fn restart(&self, ws_id: i64, env: &[(String, String)]) -> Result<(), String> {
        let executor = executor_for_workstation(Some(ws_id), &self.cluster);
        let out = crate::agent::run_as(
            &executor,
            &crate::scope::station_restart_command(env),
            crate::agent::RunAs::Root,
        )
        .await
        .map_err(|e| format!("перезапуск не запустился: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "перезапуск не запустился: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let done = format!("test -f {}", crate::scope::RESTART_DONE);
        for _ in 0..90 {
            let ready = crate::agent::run_as(&executor, &done, crate::agent::RunAs::Root)
                .await
                .is_ok_and(|o| o.status.success());
            if ready {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        Err("станция не поднялась после перезапуска за 90 с".into())
    }

    /// Доступ команды к ресурсам ядра от имени пользователя агента: токен на
    /// время команды (не дольше предела команды с запасом) и его отзыв, когда
    /// место команды отброшено. Адрес ядра для станций не задан — доступа нет.
    async fn core_access(
        &self,
    ) -> Result<(Option<CoreAccess>, Option<Arc<crate::workstation::OnDrop>>), String> {
        let Some(url) = self.core_url.clone() else {
            return Ok((None, None));
        };
        let ttl = crate::agent::command_timeout() + std::time::Duration::from_secs(60);
        let token = self
            .chat_store
            .issue_station_token(self.user_id, Some(self.chat_id), ttl)
            .await
            .map_err(|e| format!("доступ команды к ядру не выдан: {e}"))?;
        let store = self.chat_store.clone();
        let revoked = token.clone();
        let revoke = crate::workstation::OnDrop::new(move || {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    if let Err(e) = store.revoke_station_token(&revoked).await {
                        tracing::warn!("доступ команды к ядру не отозван: {e}");
                    }
                });
            }
        });
        Ok((Some(CoreAccess { url, token }), Some(Arc::new(revoke))))
    }

    /// Станция по имени из вызова или отказ текстом.
    async fn station(&self, handle: &str) -> Result<Workstation, String> {
        match self.chat_store.find_workstation(handle).await {
            Ok(Some(ws)) => Ok(ws),
            Ok(None) => Err(format!(
                "станция `{handle}` не найдена (список — инструмент stations)"
            )),
            Err(e) => Err(format!("станция `{handle}`: {e}")),
        }
    }

    /// Участник по имени (`@имя` или `имя`).
    async fn user(&self, name: &str) -> Result<i64, String> {
        let name = name.trim_start_matches('@');
        match self.chat_store.find_user_by_name(name).await {
            Ok(Some(user)) => Ok(user.id),
            Ok(None) => Err(StationError::UnknownUser(name.to_string()).to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Записать в окружение станции свежие переменные и секреты проекта чата
    /// (на сам под их кладёт перезапуск). Возвращает переменные, которых в
    /// проекте больше нет, и пометку о затёртых значениях других проектов.
    /// Чат без проекта — окружение не меняется.
    async fn refresh_env(&self, ws_id: i64) -> Result<(Vec<String>, String), String> {
        let store = &self.chat_store;
        let Some(project) = store
            .project_id_for_chat(self.chat_id)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok((Vec::new(), String::new()));
        };
        let vars = self
            .trace_store
            .project_vars_for(project, true)
            .await
            .map_err(|e| e.to_string())?;
        let mut replaced = Vec::new();
        for v in &vars {
            let value = v.value.as_deref().unwrap_or_default();
            let other = store
                .set_station_env(ws_id, project, &v.name, value, v.is_secret, self.user_id)
                .await
                .map_err(|e| e.to_string())?;
            replaced.extend(other.map(|p| (v.name.as_str(), p)));
        }
        let deleted = store
            .stations_env()
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|s| s.workstation_id == ws_id && s.project_id == Some(project))
            .filter(|s| !vars.iter().any(|v| v.name == s.name))
            .map(|s| s.name)
            .collect();
        Ok((deleted, self.replaced_note(&replaced).await))
    }

    /// Пометка для агента-админа: под этими именами на станции действовали
    /// значения других проектов, теперь — проекта чата. Окружение станции одно.
    async fn replaced_note(&self, replaced: &[(&str, i64)]) -> String {
        let mut note = String::new();
        for (var, project) in replaced {
            let project = match self.trace_store.get_project(*project).await {
                Ok(Some(p)) => p.name,
                _ => format!("#{project}"),
            };
            note.push_str(&format!(
                "\nВнимание: {var} на станции была от проекта «{project}» с другим значением — \
                 теперь действует значение проекта этого чата."
            ));
        }
        note
    }

    /// Проект текущего чата (от него — переменные и секреты для станции).
    async fn chat_project(&self) -> Result<i64, String> {
        match self.chat_store.project_id_for_chat(self.chat_id).await {
            Ok(Some(project)) => Ok(project),
            Ok(None) => Err("у чата нет проекта — переменных и секретов проекта нет".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    async fn placement_for(
        &self,
        ws: &Workstation,
        access: crate::chat::StationAccess,
    ) -> Result<Placement, String> {
        let (core, revoke) = self.core_access().await?;
        let secrets = self
            .chat_store
            .station_secret_values(ws.id)
            .await
            .unwrap_or_default();
        Ok(Placement {
            executor: executor_for_workstation(Some(ws.id), &self.cluster),
            access,
            core,
            revoke,
            secrets,
        })
    }

    async fn run_tool(&self, tool: &str, args: &Value) -> Result<String, String> {
        if tool == "stations" {
            let list = self
                .chat_store
                .list_workstations()
                .await
                .map_err(|e| e.to_string())?;
            if list.is_empty() {
                return Ok("Станций нет.".to_string());
            }
            let mut lines = Vec::new();
            for ws in &list {
                if self.is_admin {
                    lines.push(station_line(ws, None));
                } else {
                    let folders = self
                        .chat_store
                        .station_folders(ws.id, self.user_id)
                        .await
                        .unwrap_or_default();
                    if !folders.is_empty() {
                        lines.push(station_line(ws, Some(&folders)));
                    }
                }
            }
            if lines.is_empty() {
                return Ok(
                    "Тебе не выдано папок ни на одной станции — попроси агента-админа выдать доступ."
                        .to_string(),
                );
            }
            return Ok(lines.join("\n"));
        }
        let handle = str_arg(args, "station").ok_or("нужен аргумент station (ws-<номер>)")?;
        let ws = self.station(handle).await?;
        let name = station_handle(ws.id);
        let store = &self.chat_store;
        let err = |e: StationError| format!("{name}: {e}");
        match tool {
            "grant_station_folder" => {
                self.admin_only()?;
                let agent_name = str_arg(args, "agent").ok_or("нужен аргумент agent (@имя)")?;
                let folder = str_arg(args, "folder").ok_or("нужен аргумент folder")?;
                let target = self.user(agent_name).await?;
                let folder = store
                    .grant_folder(ws.id, target, folder)
                    .await
                    .map_err(err)?;
                Ok(format!(
                    "Агенту @{} выдан доступ к папке {folder} станции {name} (со всеми дочерними).",
                    agent_name.trim_start_matches('@')
                ))
            }
            "revoke_station_folder" => {
                self.admin_only()?;
                let agent_name = str_arg(args, "agent").ok_or("нужен аргумент agent (@имя)")?;
                let folder = str_arg(args, "folder").ok_or("нужен аргумент folder")?;
                let target = self.user(agent_name).await?;
                let removed = store
                    .revoke_folder(ws.id, target, folder)
                    .await
                    .map_err(err)?;
                if !removed {
                    return Err(format!(
                        "доступ к этой папке у @{} не выдан",
                        agent_name.trim_start_matches('@')
                    ));
                }
                Ok(format!(
                    "Доступ @{} к папке {folder} станции {name} отозван.",
                    agent_name.trim_start_matches('@')
                ))
            }
            "describe_station" => {
                self.admin_only()?;
                let text = str_arg(args, "description").ok_or("нужен аргумент description")?;
                store
                    .describe_workstation(ws.id, text)
                    .await
                    .map_err(|e| format!("{name}: {e}"))?;
                Ok(format!("Описание станции {name} записано."))
            }
            "apply_station_variable" => {
                self.admin_only()?;
                let var = str_arg(args, "name").ok_or("нужен аргумент name")?;
                let project = self.chat_project().await?;
                let Some((value, is_secret)) = self
                    .trace_store
                    .project_var_value(project, var)
                    .await
                    .map_err(|e| e.to_string())?
                else {
                    return Err(format!("у проекта нет переменной {var}"));
                };
                if is_secret {
                    return Err(format!(
                        "{var} — секрет; передавай его apply_station_secret"
                    ));
                }
                let replaced = store
                    .set_station_env(ws.id, project, var, &value, false, self.user_id)
                    .await
                    .map_err(|e| format!("{name}: {e}"))?;
                let env = store.station_env(ws.id).await.map_err(|e| e.to_string())?;
                self.write_env(ws.id, &env).await?;
                Ok(format!(
                    "Переменная {var} передана на станцию {name}.{}",
                    self.replaced_note(replaced.map(|p| (var, p)).as_slice())
                        .await
                ))
            }
            "apply_station_secret" => {
                self.admin_only()?;
                let secret = str_arg(args, "secret")
                    .or_else(|| str_arg(args, "name"))
                    .ok_or("нужен аргумент secret (имя секрета)")?;
                let project = self.chat_project().await?;
                let Some((value, is_secret)) = self
                    .trace_store
                    .project_var_value(project, secret)
                    .await
                    .map_err(|e| e.to_string())?
                else {
                    return Err(format!("у проекта нет секрета {secret}"));
                };
                if !is_secret {
                    return Err(format!("{secret} — переменная, а не секрет"));
                }
                let replaced = store
                    .set_station_env(ws.id, project, secret, &value, true, self.user_id)
                    .await
                    .map_err(|e| format!("{name}: {e}"))?;
                let env = store.station_env(ws.id).await.map_err(|e| e.to_string())?;
                self.write_env(ws.id, &env).await?;
                // Значение секрета не возвращается модели и не пишется в трассу
                // инструмента — только имя.
                Ok(format!(
                    "Секрет {secret} передан на станцию {name}.{}",
                    self.replaced_note(replaced.map(|p| (secret, p)).as_slice())
                        .await
                ))
            }
            "restart_station" => {
                self.admin_only()?;
                let (deleted, note) = self.refresh_env(ws.id).await?;
                let mut env = store.station_env(ws.id).await.map_err(|e| e.to_string())?;
                env.retain(|(var, _)| !deleted.contains(var));
                self.restart(ws.id, &env).await?;
                // Только после перезапуска: до него удалённый секрет ещё на
                // станции и в выводе команд должен закрываться `***`.
                for var in &deleted {
                    store
                        .remove_station_env(ws.id, var)
                        .await
                        .map_err(|e| format!("{name}: {e}"))?;
                }
                Ok(format!(
                    "Станция {name} перезапущена: процессы остановлены, файлы и папки на месте.{note}"
                ))
            }
            other => Err(format!("неизвестный инструмент станций `{other}`")),
        }
    }
}

impl Stations for RuntimeStations {
    fn place(&self, station: String) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let ws = this.station(&station).await?;
            let name = station_handle(ws.id);
            let access = if this.is_admin {
                if ws.state != "ready" {
                    return Err(format!(
                        "{name}: {}",
                        StationError::NotReady(ws.state.clone())
                    ));
                }
                crate::chat::StationAccess::Admin
            } else {
                this.chat_store
                    .station_access(ws.id, this.user_id)
                    .await
                    .map_err(|e| match e {
                        StationError::NotYours => format!(
                            "{name}: {e} — попроси агента-админа выдать доступ к папке; \
                             список — инструмент stations"
                        ),
                        e => format!("{name}: {e}"),
                    })?
            };
            this.placement_for(&ws, access).await
        })
    }

    fn mcp_place(&self) -> BoxFuture<Result<Placement, String>> {
        let this = self.clone();
        Box::pin(async move {
            let list = this
                .chat_store
                .list_workstations()
                .await
                .map_err(|e| e.to_string())?;
            for ws in list.into_iter().filter(|ws| ws.state == "ready") {
                let access = if this.is_admin {
                    Some(crate::chat::StationAccess::Admin)
                } else {
                    let folders = this
                        .chat_store
                        .station_folders(ws.id, this.user_id)
                        .await
                        .unwrap_or_default();
                    (!folders.is_empty()).then_some(crate::chat::StationAccess::Folders(folders))
                };
                if let Some(access) = access {
                    return this.placement_for(&ws, access).await;
                }
            }
            Err(
                "stdio MCP-серверу нужна станция с доступной папкой — попроси агента-админа \
                 выдать доступ (список — инструмент stations)"
                    .to_string(),
            )
        })
    }

    fn call(&self, tool: String, args: Value) -> BoxFuture<String> {
        let this = self.clone();
        Box::pin(async move {
            match this.run_tool(&tool, &args).await {
                Ok(text) => text,
                Err(e) => format!("Отказ: {e}"),
            }
        })
    }
}

/// Скрытая часть сообщения-шага: длинный вывод команды обрезается с
/// сохранением начала и конца — человеку достаточно обзора, полная трасса в БД.
fn truncate_output(output: &str) -> String {
    crate::agent::truncate_middle(
        output,
        3000,
        2000,
        1000,
        "…(вывод обрезан, полное — в трассе задачи)…",
    )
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
        trace_store,
        chat_store,
        cluster,
        centrifuge,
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::trace::{Actor, AgentSpec, CapabilityKind};

    /// Актор правок команды в тестах (имя для истории не важно).
    fn by(id: i64) -> Actor<'static> {
        Actor { id, name: "test" }
    }

    async fn temp_stores() -> (TraceStore, ChatStore, std::path::PathBuf) {
        let file =
            std::env::temp_dir().join(format!("aga_runtime_test_{}.db", uuid::Uuid::new_v4()));
        let path = file.to_string_lossy().into_owned();
        let trace = TraceStore::new(&path).await.unwrap();
        let chat = ChatStore::new(&path).await.unwrap();
        (trace, chat, file)
    }

    async fn cleanup(file: &std::path::PathBuf) {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(format!("{}-wal", file.display()));
        let _ = std::fs::remove_file(format!("{}-shm", file.display()));
    }

    /// Кластер с kubectl-заглушкой: каждый вызов пишется строкой в
    /// `kubectl.log` рядом с ней, ответ — успех (станция «перезапускается»
    /// сразу). Так видно, что рантайм делает на станции.
    fn cluster() -> Cluster {
        let dir = std::env::temp_dir().join(format!("aga_rt_kubectl_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("kubectl");
        std::fs::write(
            &fake,
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/kubectl.log\"\nexit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        Cluster {
            backend: crate::cluster::Backend::K8s,
            kubectl: fake.to_string_lossy().into_owned(),
            namespace: "default".into(),
            template: "/nonexistent.yaml".into(),
            image: "img".into(),
            ws_prefix: String::new(),
            wait_timeout_secs: 1,
        }
    }

    /// Мок LLM с последовательностью ответов: каждый запрос получает следующий
    /// (после исчерпания — последний).
    async fn mock_llm_seq(answers: Vec<&'static str>) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let idx = Arc::new(AtomicUsize::new(0));
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let answers = answers.clone();
                let idx = Arc::clone(&idx);
                async move {
                    let i = idx.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
                    // JSON-объект — сообщение ассистента целиком (с tool_calls),
                    // иначе — ответ текстом.
                    let message = serde_json::from_str::<serde_json::Value>(answers[i])
                        .ok()
                        .filter(|v| v.is_object())
                        .unwrap_or_else(
                            || serde_json::json!({"role": "assistant", "content": answers[i]}),
                        );
                    axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
                }
            }),
        );
        let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/v1"), handle)
    }

    /// Нативный вызов `ask_human` (режим LLM-подключения по умолчанию).
    const ASK_PORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Какой порт открыть?\"}"}}]}"#;
    const ASK_PORT_SHORT: &str = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"q1","type":"function","function":{"name":"ask_human","arguments":"{\"question\":\"Порт?\"}"}}]}"#;

    /// Агент пользователя `user_id` (включён, без своего подключения к LLM).
    fn spec(user_id: i64) -> AgentSpec {
        AgentSpec {
            user_id,
            description: format!("Правила агента {user_id}"),
            tools: vec!["git".to_string()],
            max_iterations: 3,
            llm_id: None,
            skills: vec![],
            mcp: vec![],
            enabled: true,
        }
    }

    /// Фикстура: агент alice, команда проекта (alice — админ, bob — участник),
    /// сессия-чат проекта. Возвращает (рантайм, id alice, id чата).
    async fn fixture(
        answer: &'static str,
    ) -> (
        AgentRuntime,
        i64,
        i64,
        TraceStore,
        ChatStore,
        std::path::PathBuf,
        tokio::task::JoinHandle<()>,
    ) {
        fixture_seq(vec![answer]).await
    }

    /// То же, но LLM отвечает по последовательности (многошаговые прогоны).
    async fn fixture_seq(
        answers: Vec<&'static str>,
    ) -> (
        AgentRuntime,
        i64,
        i64,
        TraceStore,
        ChatStore,
        std::path::PathBuf,
        tokio::task::JoinHandle<()>,
    ) {
        let (trace, chat, file) = temp_stores().await;
        let (api_url, llm_server) = mock_llm_seq(answers).await;
        let conn = trace
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "mock".into(),
                api_url,
                api_key: None,
                model_name: "m".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        trace.set_default_llm(conn).await.unwrap();
        let listener_user = chat
            .insert_user("alice", "human", false, None, None)
            .await
            .unwrap();
        let other = chat
            .insert_user("bob", "human", false, None, None)
            .await
            .unwrap();
        trace.create_agent(&spec(listener_user)).await.unwrap();
        let team = trace.create_team("rt", by(listener_user)).await.unwrap();
        trace
            .add_team_member(team, other, "member", by(1))
            .await
            .unwrap();
        let project = trace.create_project("rt", team).await.unwrap();
        let session = chat
            .open_session(project, Some("сессия"), listener_user)
            .await
            .unwrap();
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace.clone(),
            chat.clone(),
            cluster(),
            CentrifugeClient::disabled(),
        );
        (
            runtime,
            listener_user,
            session.id,
            trace,
            chat,
            file,
            llm_server,
        )
    }

    async fn user_id(chat: &ChatStore, name: &str) -> i64 {
        chat.find_user_by_name(name).await.unwrap().unwrap().id
    }

    /// Сообщение `body` от `author` в чат `chat_id`.
    async fn say(chat: &ChatStore, chat_id: i64, author: i64, body: &str) -> crate::chat::Message {
        chat.send_message(chat_id, author, body, "", None, None)
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn mention_of_bound_user_triggers_agent_answering_as_that_user() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let msg = chat
            .send_message(chat_id, bob, "@alice что за проект?", "", None, None)
            .await
            .unwrap()
            .unwrap();
        assert!(runtime.handle_message(msg.id).await);
        let messages = chat.list_messages(chat_id).await.unwrap();
        let reply = messages.last().unwrap();
        assert_ne!(reply.id, msg.id);
        // Ответ — от имени обслуживаемого пользователя.
        assert_eq!(reply.author_id, alice);
        assert_eq!(reply.body, "Готово");
        assert_eq!(reply.origin, "agent");
        // К ответу приложен артефакт, трасса задачи — в общей БД ядра.
        let artifacts = chat.list_artifacts(reply.id).await.unwrap();
        assert_eq!(artifacts.len(), 1);
        let _ = trace;
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn own_reply_of_bound_user_does_not_trigger_again() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("@alice Готово").await;
        let bob = user_id(&chat, "bob").await;
        let msg = chat
            .send_message(chat_id, bob, "@alice вопрос", "", None, None)
            .await
            .unwrap()
            .unwrap();
        assert!(runtime.handle_message(msg.id).await);
        let after_first = chat.list_messages(chat_id).await.unwrap().len();
        // Собственный ответ (даже с @alice внутри) своего агента не вызывает.
        let reply = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert!(!runtime.handle_message(reply.id).await);
        assert_eq!(
            chat.list_messages(chat_id).await.unwrap().len(),
            after_first
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn message_without_mention_does_not_trigger() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        // Ни чужое сообщение без @alice, ни сообщение самой alice агента не вызывают.
        for (author, body) in [
            (bob, "Привет всем"),
            (alice, "Я тут"),
            (alice, "@alice себе"),
        ] {
            let msg = say(&chat, chat_id, author, body).await;
            assert!(!runtime.handle_message(msg.id).await, "{body}");
        }
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 3);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn mention_of_unknown_or_unserved_user_does_not_trigger() {
        // Упоминание имени агента (а не пользователя) или пользователя без
        // агента никого не вызывает.
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let ivan = chat
            .insert_user("ivan", "human", false, None, None)
            .await
            .unwrap();
        let msg = say(&chat, chat_id, ivan, "@dev @Agent.dev @bob помогите").await;
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn ask_human_posts_question_text_to_chat_and_waits() {
        let (runtime, _alice, chat_id, trace, chat, file, llm) = fixture_seq(vec![ASK_PORT]).await;
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice подними API").await;
        assert!(runtime.handle_message(msg.id).await);
        let messages = chat.list_messages(chat_id).await.unwrap();
        let q = messages.last().unwrap();
        // В чат уходит сам вопрос, а не служебная строка с Request ID.
        assert_eq!(q.body, "Какой порт открыть?");
        assert_eq!(q.origin, "agent");
        assert!(!q.body.contains("Request ID"));
        // Запрос привязан к сообщению вопроса; задача ждёт ответа, а не «running».
        let req = trace
            .pending_for_question_message(q.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(req.agent_name, "alice");
        assert_eq!(req.chat_id, chat_id);
        let t = trace.get_trace(&req.task_id).await.unwrap().unwrap();
        assert_eq!(t.status, "waiting_human");
        // Прогон закончился — агент больше не «работает».
        assert!(trace.active_agent_runs().await.unwrap().is_empty());
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn answer_to_question_resumes_agent_from_any_participant() {
        let (runtime, alice, chat_id, trace, chat, file, llm) =
            fixture_seq(vec![ASK_PORT, "Порт 8080"]).await;
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice подними API").await;
        assert!(runtime.handle_message(msg.id).await);
        let q = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        let req = trace
            .pending_for_question_message(q.id)
            .await
            .unwrap()
            .unwrap();
        // Отвечает несвязанный участник — «ответом на сообщение-вопрос».
        let ivan = chat
            .insert_user("ivan", "human", false, None, None)
            .await
            .unwrap();
        let answer = chat
            .send_message(chat_id, ivan, "8080", "", Some(q.id), None)
            .await
            .unwrap()
            .unwrap();
        assert!(runtime.handle_message(answer.id).await);
        // Вопрос закрыт, ответ сохранён.
        assert!(trace
            .pending_for_question_message(q.id)
            .await
            .unwrap()
            .is_none());
        let t = trace.get_trace(&req.task_id).await.unwrap().unwrap();
        assert_eq!(t.status, "answered");
        // Продолжение: финальный ответ агента — от имени связанного пользователя.
        let messages = chat.list_messages(chat_id).await.unwrap();
        let last = messages.last().unwrap();
        assert_eq!(last.body, "Порт 8080");
        assert_eq!(last.origin, "agent");
        assert_eq!(last.author_id, alice);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn thread_started_from_question_is_not_an_answer() {
        let (runtime, alice, chat_id, trace, chat, file, llm) =
            fixture_seq(vec![ASK_PORT_SHORT]).await;
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice задача").await;
        let _ = alice;
        assert!(runtime.handle_message(msg.id).await);
        let q = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        let ivan = chat
            .insert_user("ivan", "human", false, None, None)
            .await
            .unwrap();
        // Нить от вопроса: её первое сообщение несёт parent_id на вопрос, но
        // живёт в другом чате — ответом это не считается.
        let (_thread, first) = chat
            .start_thread(
                chat_id,
                q.id,
                "Обсудим порты",
                "а какие варианты?",
                "",
                ivan,
            )
            .await
            .unwrap()
            .unwrap();
        assert!(!runtime.handle_message(first.id).await);
        assert!(trace
            .pending_for_question_message(q.id)
            .await
            .unwrap()
            .is_some());
        llm.abort();
        cleanup(&file).await;
    }

    #[test]
    fn long_command_output_is_truncated_short_is_kept() {
        assert_eq!(truncate_output("короткий вывод"), "короткий вывод");
        let long = "x".repeat(5000);
        let t = truncate_output(&long);
        assert!(t.chars().count() < long.chars().count());
        assert!(t.contains("вывод обрезан"));
        assert!(t.starts_with('x') && t.ends_with('x'));
    }

    #[tokio::test]
    async fn listen_channels_cover_each_bound_user_once() {
        let (trace, chat, file) = temp_stores().await;
        let u1 = chat
            .insert_user("a", "human", false, None, None)
            .await
            .unwrap();
        let u2 = chat
            .insert_user("b", "human", false, None, None)
            .await
            .unwrap();
        trace.create_agent(&spec(u1)).await.unwrap();
        trace
            .create_agent(&AgentSpec {
                enabled: false, // выключенный тоже держит подписку
                ..spec(u2)
            })
            .await
            .unwrap();
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace,
            chat,
            cluster(),
            CentrifugeClient::disabled(),
        );
        // Упоминание может прийти из любого чата и нити — слушаем общий канал.
        let channels = runtime.listen_channels().await.unwrap();
        assert_eq!(channels, vec!["common".to_string()]);
        let _ = (u1, u2);
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn without_served_users_there_is_nothing_to_listen() {
        let (trace, chat, file) = temp_stores().await;
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace,
            chat,
            cluster(),
            CentrifugeClient::disabled(),
        );
        assert!(runtime.listen_channels().await.unwrap().is_empty());
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_steps_do_not_trigger() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let call = serde_json::json!({"name": "shell", "arguments": {"command": "echo @alice"}});
        let step = chat
            .send_step(
                chat_id,
                bob,
                "echo @alice",
                "@alice",
                &call.to_string(),
                "agent",
            )
            .await
            .unwrap()
            .unwrap();
        assert!(!runtime.handle_message(step.id).await);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn thread_started_by_served_user_triggers_on_every_message() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Понял").await;
        let bob = user_id(&chat, "bob").await;
        let source = say(&chat, chat_id, bob, "Нужен отчёт").await;
        // Нить начала alice (как её агент инструментом start_thread).
        let (thread, first) = chat
            .start_thread(
                chat_id,
                source.id,
                "Отчёт",
                "@bob за какой период?",
                "",
                alice,
            )
            .await
            .unwrap()
            .unwrap();
        // Первое сообщение — её собственное: не вызывает.
        assert!(!runtime.handle_message(first.id).await);
        // Любое чужое сообщение в нити — без упоминания — вызывает её агента.
        let reply = say(&chat, thread.id, bob, "за сентябрь").await;
        assert!(runtime.handle_message(reply.id).await);
        let last = chat.list_messages(thread.id).await.unwrap().pop().unwrap();
        assert_eq!((last.author_id, last.body.as_str()), (alice, "Понял"));
        // В нити, начатой не ею, без упоминания — тишина.
        let (other, _) = chat
            .start_thread(chat_id, source.id, "Другое", "просто мысль", "", bob)
            .await
            .unwrap()
            .unwrap();
        let msg = say(&chat, other.id, bob, "ещё мысль").await;
        assert!(!runtime.handle_message(msg.id).await);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_reply_mentioning_other_served_user_triggers_their_agent() {
        // Агенты общаются как обычные участники: ответ одного с @другим
        // вызывает другого; одно сообщение может вызвать нескольких.
        let (runtime, users, chat_id, chat, file, llm, _max) =
            parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
        let (alice, bob) = (users["alice"], users["bob"]);
        let carol = chat
            .insert_user("carol", "human", false, None, None)
            .await
            .unwrap();
        let both = say(&chat, chat_id, carol, "@alice @bob оба сюда").await;
        assert!(runtime.handle_message(both.id).await);
        let authors: Vec<i64> = chat
            .list_messages(chat_id)
            .await
            .unwrap()
            .iter()
            .skip(1)
            .map(|m| m.author_id)
            .collect();
        assert_eq!(authors.len(), 2);
        assert!(authors.contains(&alice) && authors.contains(&bob));
        // Реплика alice (как её агента) с @bob вызывает агента bob.
        let from_alice = chat
            .send_message_with_origin(chat_id, alice, "@bob закоммить", "", None, None, "agent")
            .await
            .unwrap()
            .unwrap();
        assert!(runtime.handle_message(from_alice.id).await);
        let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert_eq!(last.author_id, bob);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_starts_thread_and_replies_there_trigger_it() {
        let start = r#"{"role":"assistant","content":null,"tool_calls":[{"id":"t1","type":"function","function":{"name":"start_thread","arguments":"{\"title\":\"Коммит\",\"message\":\"@bob закоммить src\"}"}}]}"#;
        let (runtime, alice, chat_id, _trace, chat, file, llm) =
            fixture_seq(vec![start, "Попросил bob в нити", "Спасибо"]).await;
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice закончи задачу").await;
        assert!(runtime.handle_message(msg.id).await);
        // Нить начата от сообщения-триггера, от имени alice, первым сообщением — просьба.
        let thread = chat
            .list_threads(chat_id)
            .await
            .unwrap()
            .pop()
            .expect("нить не начата");
        assert_eq!(
            (thread.start_message_id, thread.created_by_id),
            (Some(msg.id), alice)
        );
        let first = chat.list_messages(thread.id).await.unwrap().remove(0);
        assert_eq!(first.title.as_deref(), Some("Коммит"));
        assert_eq!(first.body, "@bob закоммить src");
        // Ответ bob в нити снова вызывает агента alice — уже в нити.
        let done = say(&chat, thread.id, bob, "готово").await;
        assert!(runtime.handle_message(done.id).await);
        let last = chat.list_messages(thread.id).await.unwrap().pop().unwrap();
        assert_eq!((last.author_id, last.body.as_str()), (alice, "Спасибо"));
        llm.abort();
        cleanup(&file).await;
    }

    #[test]
    fn sse_frames_split_on_blank_lines() {
        let mut buffer = b"data: {\"a\":1}\n\ndata: {\"b\"".to_vec();
        let pos = find_frame_end(&buffer).unwrap();
        assert_eq!(pos, 13);
        buffer.drain(..pos + 2);
        assert_eq!(String::from_utf8_lossy(&buffer), "data: {\"b\"");
        assert_eq!(find_frame_end(&buffer), None);
    }

    // === Конфиг агента (перенесено из отменённого реактивного пути): имена
    // тестов переформулированы — триггера «упомянутый агент» больше нет,
    // конфиг резолвится для привязанного агента. ===

    #[tokio::test]
    async fn bound_agent_resolves_own_rules_and_llm() {
        let (store, _chat, file) = temp_stores().await;
        let conn_a = store
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "conn-a".into(),
                api_url: "http://a/v1".into(),
                api_key: Some("key-a".into()),
                model_name: "qwen3:0.6b".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        let conn_b = store
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "conn-b".into(),
                api_url: "http://b/v1".into(),
                api_key: None,
                model_name: "qwen3:1b".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        let dev_id = store
            .create_agent(&AgentSpec {
                description: "Правила разработчика".to_string(),
                tools: vec!["git".to_string(), "make".to_string()],
                max_iterations: 4,
                llm_id: Some(conn_a),
                ..spec(1)
            })
            .await
            .unwrap();
        let deploy_id = store
            .create_agent(&AgentSpec {
                description: "Правила деплоера".to_string(),
                tools: vec!["docker".to_string()],
                max_iterations: 4,
                llm_id: Some(conn_b),
                ..spec(2)
            })
            .await
            .unwrap();

        // Агент получает свои правила, инструменты и LLM своего подключения
        // (url, ключ и модель).
        let dev = store.get_agent(dev_id).await.unwrap().unwrap();
        let dev = resolve_agent(&store, &dev).await.unwrap();
        assert_eq!(dev.prompt, "Правила разработчика");
        assert_eq!(dev.tools, vec!["git".to_string(), "make".to_string()]);
        assert_eq!(dev.max_iterations, 4);
        assert_eq!(dev.llm.api_url.as_deref(), Some("http://a/v1"));
        assert_eq!(dev.llm.api_key.as_deref(), Some("key-a"));
        assert_eq!(dev.llm.model.as_deref(), Some("qwen3:0.6b"));

        let deploy = store.get_agent(deploy_id).await.unwrap().unwrap();
        let deploy = resolve_agent(&store, &deploy).await.unwrap();
        assert_eq!(deploy.prompt, "Правила деплоера");
        assert_eq!(deploy.tools, vec!["docker".to_string()]);
        assert_eq!(deploy.llm.api_url.as_deref(), Some("http://b/v1"));
        assert!(deploy.llm.api_key.is_none());
        assert_eq!(deploy.llm.model.as_deref(), Some("qwen3:1b"));

        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_without_connection_and_default_has_no_llm() {
        let (store, _chat, file) = temp_stores().await;
        let id = store.create_agent(&spec(1)).await.unwrap();
        let agent = store.get_agent(id).await.unwrap().unwrap();
        let config = resolve_agent(&store, &agent).await.unwrap();
        assert!(config.llm.api_url.is_none());
        assert!(config.llm.api_key.is_none());
        assert!(config.llm.model.is_none());
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_without_connection_uses_default_llm() {
        let (store, _chat, file) = temp_stores().await;
        let default = store
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "default".into(),
                api_url: "http://default/v1".into(),
                api_key: Some("default-key".into()),
                model_name: "qwen3:0.6b".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        store.set_default_llm(default).await.unwrap();
        let id = store.create_agent(&spec(1)).await.unwrap();
        let agent = store.get_agent(id).await.unwrap().unwrap();
        let config = resolve_agent(&store, &agent).await.unwrap();
        assert_eq!(config.llm.api_url.as_deref(), Some("http://default/v1"));
        assert_eq!(config.llm.api_key.as_deref(), Some("default-key"));
        assert_eq!(config.llm.model.as_deref(), Some("qwen3:0.6b"));
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn bound_agent_applies_skills_and_tools() {
        let (store, _chat, file) = temp_stores().await;
        let skill = store
            .create_capability(CapabilityKind::Skill, "review", "Формат диффов", 1, "alice")
            .await
            .unwrap();
        store
            .update_capability_content(skill, "Прогон тестов и правки", 1, "alice")
            .await
            .unwrap();

        let id = store
            .create_agent(&AgentSpec {
                description: "Бэкенд".to_string(),
                tools: vec!["git".to_string(), "make".to_string()],
                skills: vec!["review".to_string()],
                ..spec(1)
            })
            .await
            .unwrap();
        let agent = store.get_agent(id).await.unwrap().unwrap();
        let config = resolve_agent(&store, &agent).await.unwrap();
        assert!(config.prompt.contains("Бэкенд"));
        assert!(config.prompt.contains("Прогон тестов и правки"));
        assert!(config.prompt.contains("review"));
        assert!(!config.prompt.contains("Формат диффов"));
        assert_eq!(config.tools, vec!["git".to_string(), "make".to_string()]);
        cleanup(&file).await;
    }

    // === Агент наследует права пользователя; выключатель ===

    #[tokio::test]
    async fn agent_does_not_answer_where_its_user_cannot_write() {
        let (runtime, _alice, _chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let carol = chat
            .insert_user("carol", "human", false, None, None)
            .await
            .unwrap();
        // Проект чужой команды (alice в ней нет): сессия carol.
        let other = trace.create_team("other", by(carol)).await.unwrap();
        let project = trace.create_project("other", other).await.unwrap();
        let session = chat
            .open_session(project, Some("чужая"), carol)
            .await
            .unwrap();
        let msg = say(&chat, session.id, carol, "@alice глянь").await;
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(session.id).await.unwrap().len(), 1);
        // Общий чат, где alice не участник, — тоже нет.
        let general = chat.create_chat(None, Some("общий"), carol).await.unwrap();
        let msg = say(&chat, general.id, carol, "@alice глянь").await;
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(general.id).await.unwrap().len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_answers_in_general_chat_where_its_user_can_write() {
        let (runtime, alice, _chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let general = chat.create_chat(None, Some("общий"), bob).await.unwrap();
        chat.add_participant(general.id, alice).await.unwrap();
        let msg = say(&chat, general.id, bob, "@alice как дела?").await;
        assert!(runtime.handle_message(msg.id).await);
        let last = chat.list_messages(general.id).await.unwrap().pop().unwrap();
        assert_eq!(last.author_id, alice);
        assert_eq!(last.body, "Готово");
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn disabled_agent_does_not_answer_for_its_user() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let agent = trace.agent_for_user(alice).await.unwrap().unwrap();
        trace.set_agent_enabled(agent.id, false).await.unwrap();
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_of_deactivated_user_does_not_answer_messages_for_them() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture(ASK_PORT).await;
        // Агент включён — молчит потому, что его пользователь деактивирован.
        assert!(trace.agent_for_user(alice).await.unwrap().unwrap().enabled);
        chat.set_user_active(alice, false).await.unwrap();
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_does_not_answer_in_chats_of_frozen_project() {
        let (runtime, _alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let project = chat.project_id_for_chat(chat_id).await.unwrap().unwrap();
        // Сообщение написано до заморозки — после неё агент на него молчит.
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
        trace.set_project_frozen(project, true).await.unwrap();
        assert!(!runtime.handle_message(msg.id).await);
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_answers_again_after_user_is_reactivated() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        chat.set_user_active(alice, false).await.unwrap();
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
        assert!(!runtime.handle_message(msg.id).await);
        chat.set_user_active(alice, true).await.unwrap();
        let msg = say(&chat, chat_id, bob, "@alice а теперь?").await;
        assert!(runtime.handle_message(msg.id).await);
        let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert_eq!(last.author_id, alice);
        assert_eq!(last.body, "Готово");
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_of_deactivated_user_finishes_current_step_and_starts_no_new_one() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        // LLM: на первом же запросе пользователя агента деактивируют (агент
        // уже в шаге), ответ — вызов инструмента `stations`; второй ответ
        // был бы финальным текстом.
        let requests = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = {
            let requests = Arc::clone(&requests);
            let chat = chat.clone();
            axum::Router::new().route(
                "/v1/chat/completions",
                axum::routing::post(move || {
                    let requests = Arc::clone(&requests);
                    let chat = chat.clone();
                    async move {
                        let n = requests.fetch_add(1, Ordering::SeqCst);
                        let message = if n == 0 {
                            chat.set_user_active(alice, false).await.unwrap();
                            serde_json::json!({"role": "assistant", "content": null, "tool_calls": [
                                {"id": "s1", "type": "function",
                                 "function": {"name": "stations", "arguments": "{}"}}]})
                        } else {
                            serde_json::json!({"role": "assistant", "content": "Готово"})
                        };
                        axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
                    }
                }),
            )
        };
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let conn = trace
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "stop".into(),
                api_url: format!("http://{addr}/v1"),
                api_key: None,
                model_name: "m".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        trace.set_default_llm(conn).await.unwrap();

        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice глянь станции").await;
        assert!(runtime.handle_message(msg.id).await);
        // Начатый шаг доделан: вызов `stations` выполнен и лежит в чате.
        let messages = chat.list_messages(chat_id).await.unwrap();
        let after: Vec<_> = messages.iter().filter(|m| m.id > msg.id).collect();
        assert_eq!(after.len(), 1, "{after:?}");
        assert_eq!(after[0].kind, KIND_STEP);
        assert_eq!(after[0].author_id, alice);
        // Нового шага нет: модель больше не спрашивали, финального ответа нет.
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert!(trace
            .task_statuses()
            .await
            .unwrap()
            .contains(&"stopped".to_string()));
        server.abort();
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn re_enabled_agent_answers_for_its_user() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let agent = trace.agent_for_user(alice).await.unwrap().unwrap();
        trace.set_agent_enabled(agent.id, false).await.unwrap();
        trace.set_agent_enabled(agent.id, true).await.unwrap();
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice ты тут?").await;
        assert!(runtime.handle_message(msg.id).await);
        let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert_eq!(last.author_id, alice);
        llm.abort();
        cleanup(&file).await;
    }

    /// Мок LLM, записывающий тела запросов; отвечает текстом «Готово».
    async fn recording_llm() -> (
        String,
        Arc<StdMutex<Vec<serde_json::Value>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen: Arc<StdMutex<Vec<serde_json::Value>>> = Default::default();
        let rec = seen.clone();
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                let rec = rec.clone();
                async move {
                    rec.lock().unwrap().push(body);
                    axum::Json(serde_json::json!({
                        "choices": [{"message": {"role": "assistant", "content": "Готово"}}]
                    }))
                }
            }),
        );
        let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/v1"), seen, handle)
    }

    #[tokio::test]
    async fn agent_tools_skills_mcp_and_llm_are_same_in_every_project() {
        let (trace, chat, file) = temp_stores().await;
        let (api_url, seen, llm) = recording_llm().await;
        let conn = trace
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "own".into(),
                api_url,
                api_key: None,
                model_name: "own-model".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        let (mcp_url, mcp, _mcp_seen) = crate::mcp::tests::http_server().await;
        trace
            .create_mcp_server(&crate::trace::McpServerSpec {
                name: "gh".into(),
                transport: "http".into(),
                url: mcp_url,
                command: String::new(),
                api_key: None,
            })
            .await
            .unwrap();
        trace
            .create_capability(CapabilityKind::Skill, "review", "Чеклист ревью", 1, "x")
            .await
            .unwrap();
        let coder = chat
            .insert_user("coder", "human", false, None, None)
            .await
            .unwrap();
        trace
            .create_agent(&AgentSpec {
                tools: vec!["git".into(), "make".into()],
                skills: vec!["review".into()],
                mcp: vec!["gh".into()],
                llm_id: Some(conn),
                ..spec(coder)
            })
            .await
            .unwrap();
        // Два проекта двух разных команд, coder — в обеих.
        let mut sessions = Vec::new();
        for (team_name, owner_name) in [("a", "alice"), ("b", "bob")] {
            let owner = chat
                .insert_user(owner_name, "human", false, None, None)
                .await
                .unwrap();
            let team = trace.create_team(team_name, by(owner)).await.unwrap();
            trace
                .add_team_member(team, coder, "member", by(1))
                .await
                .unwrap();
            let project = trace.create_project(team_name, team).await.unwrap();
            let session = chat
                .open_session(project, Some("сессия"), owner)
                .await
                .unwrap();
            sessions.push((session.id, owner));
        }
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace.clone(),
            chat.clone(),
            cluster(),
            CentrifugeClient::disabled(),
        );
        for (session, owner) in &sessions {
            let msg = say(&chat, *session, *owner, "@coder посмотри").await;
            assert!(runtime.handle_message(msg.id).await);
        }
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 2);
        let system =
            |r: &serde_json::Value| r["messages"][0]["content"].as_str().unwrap().to_string();
        let tool_names = |r: &serde_json::Value| -> Vec<String> {
            r["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["function"]["name"].as_str().unwrap().to_string())
                .collect()
        };
        // Тот же промпт со скиллом, те же инструменты (с MCP), та же модель.
        assert_eq!(system(&requests[0]), system(&requests[1]));
        assert!(system(&requests[0]).contains("Чеклист ревью"));
        assert!(system(&requests[0]).contains("git"));
        assert_eq!(tool_names(&requests[0]), tool_names(&requests[1]));
        assert!(
            tool_names(&requests[0])
                .iter()
                .any(|n| n.starts_with("gh__")),
            "{:?}",
            tool_names(&requests[0])
        );
        assert_eq!(requests[0]["model"], "own-model");
        assert_eq!(requests[1]["model"], "own-model");
        llm.abort();
        mcp.abort();
        cleanup(&file).await;
    }

    // === Параллелизм рантайма: разные агенты станции работают одновременно,
    // один агент — строго последовательно; redelivery не дублирует запуск. ===

    /// Мок LLM с задержкой: отвечает фиксированным текстом и считает пик
    /// одновременных in-flight запросов.
    async fn mock_llm_slow(
        answer: &'static str,
        delay_ms: u64,
    ) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let max = Arc::new(AtomicUsize::new(0));
        let inflight = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (max2, inflight2) = (Arc::clone(&max), Arc::clone(&inflight));
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move || {
                let max = Arc::clone(&max2);
                let inflight = Arc::clone(&inflight2);
                async move {
                    let cur = inflight.fetch_add(1, Ordering::SeqCst) + 1;
                    max.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    inflight.fetch_sub(1, Ordering::SeqCst);
                    axum::Json(serde_json::json!({
                        "choices": [{"message": {"role": "assistant", "content": answer}}]
                    }))
                }
            }),
        );
        let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/v1"), max, handle)
    }

    /// Фикстура параллелизма: агенты (имя, пользователь) привязаны к своим
    /// юзерам, одна ready-станция, одна сессия. Возвращает рантайм, id юзеров
    /// по имени, id чата и счётчик пика одновременных LLM-запросов.
    #[allow(clippy::type_complexity)]
    async fn parallel_fixture(
        agents: &[(&str, &str)],
    ) -> (
        AgentRuntime,
        HashMap<String, i64>,
        i64,
        ChatStore,
        std::path::PathBuf,
        tokio::task::JoinHandle<()>,
        Arc<AtomicUsize>,
    ) {
        parallel_fixture_with_delay(agents, 150).await
    }

    /// То же с заданной задержкой ответа LLM (мс).
    #[allow(clippy::type_complexity)]
    async fn parallel_fixture_with_delay(
        agents: &[(&str, &str)],
        delay_ms: u64,
    ) -> (
        AgentRuntime,
        HashMap<String, i64>,
        i64,
        ChatStore,
        std::path::PathBuf,
        tokio::task::JoinHandle<()>,
        Arc<AtomicUsize>,
    ) {
        let (trace, chat, file) = temp_stores().await;
        let (api_url, max, llm_server) = mock_llm_slow("Готово", delay_ms).await;
        let conn = trace
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "mock".into(),
                api_url,
                api_key: None,
                model_name: "m".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        trace.set_default_llm(conn).await.unwrap();
        // Агент у пользователя один: имя агента — только метка в тестах.
        let mut users: HashMap<String, i64> = HashMap::new();
        let mut order = Vec::new();
        for (agent_name, user_name) in agents {
            let uid = chat
                .insert_user(user_name, "human", false, None, None)
                .await
                .unwrap();
            users.insert((*user_name).to_string(), uid);
            order.push(uid);
            trace
                .create_agent(&AgentSpec {
                    description: format!("Правила {agent_name}"),
                    max_iterations: 1,
                    ..spec(uid)
                })
                .await
                .unwrap();
        }
        let owner = order[0];
        let team = trace.create_team("par", by(owner)).await.unwrap();
        for uid in &order[1..] {
            trace
                .add_team_member(team, *uid, "member", by(1))
                .await
                .unwrap();
        }
        let project = trace.create_project("par", team).await.unwrap();
        let session = chat
            .open_session(project, Some("сессия"), owner)
            .await
            .unwrap();
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace,
            chat.clone(),
            cluster(),
            CentrifugeClient::disabled(),
        );
        (runtime, users, session.id, chat, file, llm_server, max)
    }

    #[tokio::test]
    async fn same_agent_two_messages_serialize() {
        let (runtime, _users, chat_id, chat, file, llm, max) =
            parallel_fixture(&[("dev", "alice")]).await;
        let carol = chat
            .insert_user("carol", "human", false, None, None)
            .await
            .unwrap();
        let m1 = say(&chat, chat_id, carol, "@alice первое").await;
        let m2 = say(&chat, chat_id, carol, "@alice второе").await;
        let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
        assert!(a && b);
        // Один агент никогда не был в двух экземплярах одновременно.
        assert_eq!(max.load(Ordering::SeqCst), 1);
        // Оба ответа записаны: вопрос, вопрос, ответ, ответ.
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn different_agents_run_in_parallel() {
        let (runtime, users, chat_id, chat, file, llm, max) =
            parallel_fixture(&[("dev", "alice"), ("docs", "bob")]).await;
        let carol = chat
            .insert_user("carol", "human", false, None, None)
            .await
            .unwrap();
        let m1 = say(&chat, chat_id, carol, "@alice задача dev").await;
        let m2 = say(&chat, chat_id, carol, "@bob задача docs").await;
        let _ = users;
        let (a, b) = tokio::join!(runtime.handle_message(m1.id), runtime.handle_message(m2.id));
        assert!(a && b);
        // Разные агенты пересеклись в LLM одновременно.
        assert_eq!(max.load(Ordering::SeqCst), 2);
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 4);
        llm.abort();
        cleanup(&file).await;
    }

    /// Сообщения занятому агенту ждут его очереди, не занимая слоты общего
    /// параллелизма: другой агент стартует сразу, а не после очереди первого.
    #[tokio::test]
    async fn queued_runs_of_busy_agent_do_not_block_other_agents() {
        let (runtime, _users, chat_id, chat, file, llm, _max) =
            parallel_fixture_with_delay(&[("dev", "alice"), ("docs", "bob")], 400).await;
        let runtime = runtime.with_max_concurrent_runs(2);
        let carol = chat
            .insert_user("carol", "human", false, None, None)
            .await
            .unwrap();
        let m1 = say(&chat, chat_id, carol, "@alice первое").await;
        let m2 = say(&chat, chat_id, carol, "@alice второе").await;
        let m3 = say(&chat, chat_id, carol, "@bob третье").await;
        let started = std::time::Instant::now();
        let (a, b, (c, docs_done)) = tokio::join!(
            runtime.handle_message(m1.id),
            runtime.handle_message(m2.id),
            async {
                let ok = runtime.handle_message(m3.id).await;
                (ok, started.elapsed())
            },
        );
        assert!(a && b && c);
        // docs отработал за один прогон (~400 мс), не дожидаясь двух прогонов dev.
        assert!(
            docs_done < std::time::Duration::from_millis(750),
            "{docs_done:?}"
        );
        llm.abort();
        cleanup(&file).await;
    }

    /// Пинг-понг агентов без человека ограничен: после `AGA_MAX_AGENT_CHAIN`
    /// агентских сообщений подряд следующее никого не вызывает; реплика
    /// человека сбрасывает счёт.
    #[tokio::test]
    async fn long_agent_chain_without_human_stops_triggering() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        say(&chat, chat_id, bob, "начинаем").await;
        let limit = crate::chat::max_agent_chain();
        let mut ids = Vec::new();
        for i in 0..=limit {
            let m = chat
                .send_message_with_origin(
                    chat_id,
                    bob,
                    &format!("@alice шаг {i}"),
                    "",
                    None,
                    None,
                    "agent",
                )
                .await
                .unwrap()
                .unwrap();
            ids.push(m.id);
        }
        // limit-е подряд ещё вызывает, limit+1-е — уже нет.
        assert_eq!(runtime.route(ids[limit as usize - 1]).await.len(), 1);
        assert!(runtime.route(ids[limit as usize]).await.is_empty());
        // Человек вмешался — агентские сообщения снова вызывают.
        say(&chat, chat_id, bob, "продолжайте").await;
        let next = chat
            .send_message_with_origin(chat_id, bob, "@alice снова", "", None, None, "agent")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(runtime.route(next.id).await.len(), 1);
        llm.abort();
        cleanup(&file).await;
    }

    /// Упавший прогон (LLM не настроена) отвечает ошибкой в чат и закрывает
    /// задачу статусом `failed`, а не оставляет её `running` навсегда.
    #[tokio::test]
    async fn failed_run_marks_task_failed() {
        let (runtime, _alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        trace.clear_default_llm().await.unwrap();
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice сделай").await;
        assert!(runtime.handle_message(msg.id).await);
        assert_eq!(trace.task_statuses().await.unwrap(), vec!["failed"]);
        let last = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert!(last.body.starts_with("Ошибка"), "{}", last.body);
        llm.abort();
        cleanup(&file).await;
    }

    #[test]
    fn seen_set_forgets_ids_far_below_watermark() {
        let state = RuntimeState::default();
        for id in 1..=(2 * SEEN_WINDOW + 1) {
            assert!(state.mark_seen(id));
        }
        // Память ограничена окном, свежий id — по-прежнему дубль.
        assert!(state.seen.lock().unwrap().len() as i64 <= SEEN_WINDOW + 1);
        assert!(!state.mark_seen(2 * SEEN_WINDOW + 1));
    }

    #[tokio::test]
    async fn redelivered_event_triggers_single_run() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let msg = say(&chat, chat_id, bob, "@alice дубли?").await;
        let data = serde_json::json!({"type": "message", "chat_id": chat_id, "message_id": msg.id});
        runtime.on_event(&data).await;
        runtime.on_event(&data).await; // redelivery того же message_id
        for _ in 0..100 {
            if chat.list_messages(chat_id).await.unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // Ровно один ответ, несмотря на два события.
        assert_eq!(chat.list_messages(chat_id).await.unwrap().len(), 2);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn message_missed_by_stream_is_caught_up_once_old_ones_are_not() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        // До старта процесса: старое упоминание рантайм не трогает.
        say(&chat, chat_id, bob, "@alice старое").await;
        runtime.mark_start().await;
        // Стрим не подключён (переподключение, рестарт Centrifugo) — события нет.
        let missed = say(&chat, chat_id, bob, "@alice пропущенное").await;
        runtime.catch_up().await;
        for _ in 0..100 {
            if chat.list_messages(chat_id).await.unwrap().len() >= 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Запоздалое событие того же сообщения и повторная догрузка — не дубли.
        let data =
            serde_json::json!({"type": "message", "chat_id": chat_id, "message_id": missed.id});
        runtime.on_event(&data).await;
        runtime.catch_up().await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let messages = chat.list_messages(chat_id).await.unwrap();
        // Два упоминания + один ответ — на пропущенное, не на старое.
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[2].origin, "agent");
        assert!(messages[2].id > missed.id);
        llm.abort();
        cleanup(&file).await;
    }

    // === Станции: агент-админ, папки, окружение ===

    async fn ready_station(chat: &ChatStore, name: &str) -> i64 {
        let ws = chat.create_workstation(name, None).await.unwrap();
        chat.set_workstation_state(ws.id, "ready").await.unwrap();
        ws.id
    }

    fn st(id: i64) -> String {
        format!("ws-{id}")
    }

    async fn tool(
        runtime: &AgentRuntime,
        user: i64,
        chat_id: i64,
        is_admin: bool,
        name: &str,
        args: Value,
    ) -> String {
        runtime
            .stations_for(user, chat_id, is_admin)
            .call(name.to_string(), args)
            .await
    }

    fn station_log(runtime: &AgentRuntime) -> String {
        let log = std::path::Path::new(&runtime.cluster.kubectl).with_file_name("kubectl.log");
        std::fs::read_to_string(log).unwrap_or_default()
    }

    const RESTART: &str = "/usr/local/bin/aga-restart";

    fn last_restart(runtime: &AgentRuntime) -> String {
        let log = station_log(runtime);
        let Some(start) = log.rfind("mkdir -p /etc/aga") else {
            return String::new();
        };
        let tail = &log[start..];
        let end = tail
            .find(RESTART)
            .map(|i| i + RESTART.len())
            .unwrap_or(tail.len());
        let head = log[..start].rfind('\n').map(|i| i + 1).unwrap_or(0);
        format!("{}{}", &log[head..start], &tail[..end])
    }

    async fn project_of(chat: &ChatStore, chat_id: i64) -> i64 {
        chat.project_id_for_chat(chat_id).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn admin_agent_enters_any_station_as_root() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let ws = ready_station(&chat, "build").await;
        let place = runtime
            .stations_for(alice, chat_id, true)
            .place(st(ws))
            .await
            .unwrap();
        assert_eq!(place.access, crate::chat::StationAccess::Admin);
        llm.abort();
        cleanup(&file).await;
    }

    /// На dev-стенде имя контейнера — с префиксом инстанса; агенту станция
    /// называется `ws-<id>`, и это имя принимают остальные инструменты.
    #[tokio::test]
    async fn station_name_for_agent_has_no_container_prefix() {
        let (mut runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        runtime.cluster.ws_prefix = "aga-alice-".into();
        let ws = ready_station(&chat, "build").await;
        let none = serde_json::json!({});
        let list = tool(&runtime, alice, chat_id, true, "stations", none).await;
        let name = list.split_whitespace().next().unwrap().to_string();
        assert_eq!(name, st(ws), "{list}");
        let args = serde_json::json!({"station": name, "description": "сборка"});
        let answer = tool(&runtime, alice, chat_id, true, "describe_station", args).await;
        assert_eq!(answer, format!("Описание станции {} записано.", st(ws)));
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn admin_agent_grants_ordinary_agent_folder_access() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "grant_station_folder",
            serde_json::json!({"station": st(ws), "agent": "@bob", "folder": "/work/project"}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        assert_eq!(
            chat.station_folders(ws, bob).await.unwrap(),
            vec!["/work/project".to_string()]
        );
        let place = runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .unwrap();
        assert_eq!(
            place.access,
            crate::chat::StationAccess::Folders(vec!["/work/project".into()])
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn ordinary_agent_can_receive_several_folders_on_station() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        for folder in ["/work/project", "/var/log/app"] {
            let answer = tool(
                &runtime,
                alice,
                chat_id,
                true,
                "grant_station_folder",
                serde_json::json!({"station": st(ws), "agent": "bob", "folder": folder}),
            )
            .await;
            assert!(!answer.starts_with("Отказ"), "{answer}");
        }
        let place = runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .unwrap();
        assert_eq!(
            place.access,
            crate::chat::StationAccess::Folders(vec![
                "/var/log/app".into(),
                "/work/project".into()
            ])
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn admin_agent_revokes_granted_folder_access() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        tool(
            &runtime,
            alice,
            chat_id,
            true,
            "grant_station_folder",
            serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
        )
        .await;
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "revoke_station_folder",
            serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        assert!(runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .is_err());
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn ordinary_agent_without_grant_does_not_work_on_station() {
        let (runtime, _alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        let err = runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .unwrap_err();
        assert!(err.contains("попроси агента-админа"), "{err}");
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn ordinary_agent_runs_mcp() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        // Без доступа MCP не запускается.
        assert!(runtime
            .stations_for(bob, chat_id, false)
            .mcp_place()
            .await
            .is_err());
        tool(
            &runtime,
            alice,
            chat_id,
            true,
            "grant_station_folder",
            serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
        )
        .await;
        let place = runtime
            .stations_for(bob, chat_id, false)
            .mcp_place()
            .await
            .unwrap();
        assert_eq!(
            place.access,
            crate::chat::StationAccess::Folders(vec!["/work/project".into()])
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn ordinary_agent_asks_admin_agent_for_more_access() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ws = ready_station(&chat, "build").await;
        let refused = runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .unwrap_err();
        assert!(refused.contains("попроси агента-админа"), "{refused}");
        // Попросил — админ выдал, доступ появился.
        tool(
            &runtime,
            alice,
            chat_id,
            true,
            "grant_station_folder",
            serde_json::json!({"station": st(ws), "agent": "bob", "folder": "/work/project"}),
        )
        .await;
        assert!(runtime
            .stations_for(bob, chat_id, false)
            .place(st(ws))
            .await
            .is_ok());
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn work_request_reaches_admin_agent_as_chat_message_from_non_admin() {
        let (runtime, _alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let bob = user_id(&chat, "bob").await;
        let ops = chat
            .insert_user("ops", "bot", false, None, None)
            .await
            .unwrap();
        let agent = trace
            .create_agent(&AgentSpec {
                user_id: ops,
                ..spec(ops)
            })
            .await
            .unwrap();
        trace.set_agent_admin(agent, true).await.unwrap();
        let team = trace
            .get_project(project_of(&chat, chat_id).await)
            .await
            .unwrap()
            .unwrap()
            .team_id
            .unwrap();
        trace
            .add_team_member(team, ops, "member", by(1))
            .await
            .unwrap();
        let msg = say(&chat, chat_id, bob, "@ops поставь пакет на станции").await;
        assert!(runtime.handle_message(msg.id).await);
        let reply = chat.list_messages(chat_id).await.unwrap().pop().unwrap();
        assert_eq!(reply.author_id, ops);
        assert_eq!(reply.origin, "agent");
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn admin_agent_applies_project_variable_to_station_on_request() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let project = project_of(&chat, chat_id).await;
        trace
            .set_project_var(project, "MODE", "dev-mode", false, alice)
            .await
            .unwrap();
        let ws = ready_station(&chat, "build").await;
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "apply_station_variable",
            serde_json::json!({"station": st(ws), "name": "MODE"}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        assert_eq!(
            chat.station_env(ws).await.unwrap(),
            vec![("MODE".to_string(), "dev-mode".to_string())]
        );
        assert!(
            station_log(&runtime).contains("MODE=") && station_log(&runtime).contains("dev-mode")
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn admin_agent_applies_project_secret_to_station_by_name() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let project = project_of(&chat, chat_id).await;
        trace
            .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
            .await
            .unwrap();
        let ws = ready_station(&chat, "build").await;
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "apply_station_secret",
            serde_json::json!({"station": st(ws), "secret": "TOKEN"}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        assert!(!answer.contains("s3cr3t-value-99"), "{answer}");
        assert_eq!(
            chat.station_env(ws).await.unwrap(),
            vec![("TOKEN".to_string(), "s3cr3t-value-99".to_string())]
        );
        assert!(
            station_log(&runtime).contains("TOKEN=")
                && station_log(&runtime).contains("s3cr3t-value-99")
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn secret_value_is_not_returned_to_model_as_tool_result() {
        let (runtime, alice, chat_id, trace, chat, _file, _llm) = fixture("Готово").await;
        let project = project_of(&chat, chat_id).await;
        trace
            .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
            .await
            .unwrap();
        let ws = ready_station(&chat, "build").await;
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "apply_station_secret",
            serde_json::json!({"station": st(ws), "secret": "TOKEN"}),
        )
        .await;
        assert!(!answer.contains("s3cr3t-value-99"), "{answer}");
    }

    #[tokio::test]
    async fn admin_agent_restarts_station_on_request() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let ws = ready_station(&chat, "build").await;
        let before = station_log(&runtime).matches(RESTART).count();
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "restart_station",
            serde_json::json!({"station": st(ws)}),
        )
        .await;
        assert!(
            answer.starts_with(&format!("Станция {} перезапущена", st(ws))),
            "{answer}"
        );
        assert_eq!(station_log(&runtime).matches(RESTART).count(), before + 1);
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn restart_with_new_project_variables_and_secrets_shows_new_values() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let project = project_of(&chat, chat_id).await;
        trace
            .set_project_var(project, "MODE", "old-mode", false, alice)
            .await
            .unwrap();
        trace
            .set_project_var(project, "TOKEN", "old-token", true, 1)
            .await
            .unwrap();
        let ws = ready_station(&chat, "build").await;
        trace
            .set_project_var(project, "MODE", "new-mode", false, alice)
            .await
            .unwrap();
        trace
            .set_project_var(project, "TOKEN", "new-token", true, 1)
            .await
            .unwrap();
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "restart_station",
            serde_json::json!({"station": st(ws)}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        let restart = last_restart(&runtime);
        assert!(
            restart.contains("new-mode") && restart.contains("new-token"),
            "{restart}"
        );
        assert!(!restart.contains("old-mode"), "{restart}");
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn restart_removes_variables_deleted_from_project_and_warns_about_foreign() {
        let (runtime, alice, chat_id, trace, chat, file, llm) = fixture("Готово").await;
        let project = project_of(&chat, chat_id).await;
        let ws = ready_station(&chat, "build").await;
        for (from, name, value) in [
            (project, "TYPO", "typo-value"),
            (project + 100, "THEIRS", "theirs-value"),
            (project + 100, "SHARED", "their-shared"),
        ] {
            chat.set_station_env(ws, from, name, value, false, alice)
                .await
                .unwrap();
        }
        trace
            .set_project_var(project, "SHARED", "our-shared", false, alice)
            .await
            .unwrap();
        let answer = tool(
            &runtime,
            alice,
            chat_id,
            true,
            "restart_station",
            serde_json::json!({"station": st(ws)}),
        )
        .await;
        assert!(!answer.starts_with("Отказ"), "{answer}");
        assert!(
            answer.contains("SHARED на станции была от проекта"),
            "{answer}"
        );
        assert!(!last_restart(&runtime).contains("typo-value"));
        // Переменные другого проекта, которых у этого нет, остаются.
        assert_eq!(
            chat.station_env(ws).await.unwrap(),
            vec![
                ("SHARED".to_string(), "our-shared".to_string()),
                ("THEIRS".to_string(), "theirs-value".to_string()),
            ]
        );
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn agent_does_not_take_station_by_itself() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let ws = ready_station(&chat, "build").await;
        for tool_name in ["take_station", "release_station", "hand_over_station"] {
            let answer = tool(
                &runtime,
                alice,
                chat_id,
                true,
                tool_name,
                serde_json::json!({"station": st(ws), "to": "bob", "message": "x"}),
            )
            .await;
            assert!(answer.starts_with("Отказ"), "{tool_name}: {answer}");
        }
        assert!(chat.all_station_folders(ws).await.unwrap().is_empty());
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn station_cannot_be_released_or_handed_over() {
        let (runtime, alice, chat_id, _trace, chat, file, llm) = fixture("Готово").await;
        let ws = ready_station(&chat, "build").await;
        for tool_name in ["release_station", "hand_over_station", "invite_to_station"] {
            let answer = tool(
                &runtime,
                alice,
                chat_id,
                true,
                tool_name,
                serde_json::json!({"station": st(ws), "to": "bob", "guest": "bob"}),
            )
            .await;
            assert!(answer.starts_with("Отказ"), "{tool_name}: {answer}");
        }
        llm.abort();
        cleanup(&file).await;
    }

    #[tokio::test]
    async fn model_of_admin_agent_does_not_see_project_secret_values() {
        let (trace, chat, file) = temp_stores().await;
        let (api_url, llm, bodies) = recording_llm_seq(vec![
            r#"{"role":"assistant","content":null,"tool_calls":[{"id":"s1","type":"function","function":{"name":"apply_station_secret","arguments":"{\"station\":\"ws-1\",\"secret\":\"TOKEN\"}"}}]}"#,
            r#"{"role":"assistant","content":"Готово"}"#,
        ])
        .await;
        let conn = trace
            .create_llm_connection(&crate::trace::LlmConnectionSpec {
                name: "mock".into(),
                api_url,
                api_key: None,
                model_name: "m".into(),
                native_tools: true,
                max_tokens: None,
                temperature: None,
            })
            .await
            .unwrap();
        trace.set_default_llm(conn).await.unwrap();
        let alice = chat
            .insert_user("alice", "human", false, None, None)
            .await
            .unwrap();
        let bob = chat
            .insert_user("bob", "human", false, None, None)
            .await
            .unwrap();
        let agent = trace.create_agent(&spec(alice)).await.unwrap();
        trace.set_agent_admin(agent, true).await.unwrap();
        let team = trace.create_team("rt", by(alice)).await.unwrap();
        trace
            .add_team_member(team, bob, "member", by(1))
            .await
            .unwrap();
        let project = trace.create_project("rt", team).await.unwrap();
        trace
            .set_project_var(project, "TOKEN", "s3cr3t-value-99", true, 1)
            .await
            .unwrap();
        let session = chat
            .open_session(project, Some("сессия"), alice)
            .await
            .unwrap();
        let ws = ready_station(&chat, "build").await;
        assert_eq!(ws, 1);
        let runtime = AgentRuntime::new(
            LlmClient::new(),
            trace.clone(),
            chat.clone(),
            cluster(),
            CentrifugeClient::disabled(),
        );
        let msg = say(
            &chat,
            session.id,
            bob,
            "@alice передай секрет TOKEN на станцию",
        )
        .await;
        assert!(runtime.handle_message(msg.id).await);
        let requests = bodies.lock().unwrap().clone();
        assert_eq!(requests.len(), 2);
        for body in &requests {
            let text = body.to_string();
            assert!(!text.contains("s3cr3t-value-99"), "{text}");
        }
        let messages = chat.list_messages(session.id).await.unwrap();
        for m in &messages {
            assert!(!m.body.contains("s3cr3t-value-99"), "{}", m.body);
            assert!(!m.hidden.contains("s3cr3t-value-99"), "{}", m.hidden);
            if let Some(call) = &m.tool_call {
                assert!(!call.contains("s3cr3t-value-99"), "{call}");
            }
        }
        llm.abort();
        cleanup(&file).await;
    }

    /// Мок LLM с записью тел запросов и последовательностью ответов.
    async fn recording_llm_seq(
        answers: Vec<&'static str>,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let idx = Arc::new(AtomicUsize::new(0));
        let bodies: Arc<std::sync::Mutex<Vec<serde_json::Value>>> = Arc::default();
        let bodies2 = bodies.clone();
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                let answers = answers.clone();
                let idx = Arc::clone(&idx);
                let bodies2 = bodies2.clone();
                async move {
                    bodies2.lock().unwrap().push(body);
                    let i = idx.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
                    let message: serde_json::Value = serde_json::from_str(answers[i]).unwrap();
                    axum::Json(serde_json::json!({ "choices": [{ "message": message }] }))
                }
            }),
        );
        let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}/v1"), handle, bodies)
    }
}
