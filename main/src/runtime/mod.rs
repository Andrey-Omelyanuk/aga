//! Агент-рантайм: режим `aga agent` — отдельный процесс того же бинаря.
//!
//! HTTP-сервер (`aga`) про агентов ничего не знает: он пишет сообщения в БД и
//! публикует события в Centrifugo. Этот процесс подписан на общий канал
//! (`common`: туда попадает каждое сообщение любого чата и нити; серверная
//! подписка — из `subscriber_jwt`) и обслуживает пользователей, к которым
//! привязаны агенты (`agents.user_id`, у пользователя не больше одного агента):
//! агент отвечает от имени своего пользователя X (`messages.origin='agent'` —
//! служебная пометка, агентам не видна).
//!
//! Centrifugo — обязательная зависимость: нет подписки — агенты молчат (чат при
//! этом работает). Внутренней запасной шины нет намеренно: один источник событий
//! проще.
//!
//! # Что вызывает агента
//!
//! В любом чате, где X участник и может писать (`access::can_write`: агент
//! наследует права пользователя), и только если агент включён; бот отвечает лишь
//! тем, с кем состоит в одной команде (`access::agent_answers`):
//!
//! - чужое сообщение упоминает `@X` (`chat::mentioned_names`; имя агента
//!   триггером не является — только имя пользователя). В чат X позвало само
//!   сообщение (`chat/members.rs`); кого позвать нельзя, того `@имя` не зовёт — это
//!   обычный текст, и достаётся он дежурному;
//! - любое чужое сообщение в нити, которую начал X (`chats.created_by_id`);
//! - чужой ответ (`parent_id`) на сообщение агента X с файлом: это замечание к
//!   его ролику, картинке или отчёту. Ответ на обычный текст агента его не
//!   зовёт — иначе «спасибо» запускало бы работу;
//! - ответ (`parent_id`) на вопрос агента (`ask_human`) в том же чате — от
//!   любого участника (`route_answer`): запрос закрывается, продолжает агент
//!   автора вопроса. Ответить он не может (выключен, X больше не пишет в этот
//!   чат) — запрос остаётся открытым;
//! - сообщение по расписанию (`Message::scheduled`) — только бота, который поставил
//!   задачу; ход прогона в её нити не зовёт никого, упомянутых зовёт отчёт в самом
//!   чате (`runtime/schedule.rs`);
//! - сообщение человека без обращения в чате проекта (не в нити): никто не
//!   упомянут, и это не ответ другому человеку. Сразу после вопроса агента оно —
//!   ответ на вопрос, иначе достаётся дежурному (`access::duty_agent`).
//!   Пока дежурный занят, такие сообщения копятся, и отвечает он на них одним
//!   прогоном (`RuntimeState::duty_waiting`).
//!
//! Сообщение с `@team` или `@here` человек пишет людям (`Message::is_to_people`):
//! на него отвечают только боты, названные рядом по имени, и тот, на чей вопрос оно
//! отвечает (`parent_id`) — иначе вопрос остался бы ждать. Ни начатая нить, ни ответ
//! на файл, ни дежурство, ни место сразу после вопроса агента не вызывают; агент
//! человека молчит, даже если этого человека назвали.
//!
//! # Суперадмин — отдельный процесс
//!
//! Суперадмин кластера работает в своём процессе (`aga superadmin`, `Serves`):
//! учётка Kubernetes с полными правами есть только у его пода, и рантайм обычных
//! агентов до неё не достаёт. Код один, делят они чаты: закрытые
//! (`Chat::is_private`) — суперадмину, остальные — `aga agent`; каждый слушает
//! свой канал, при старте убирает следы только своего прошлого процесса.
//! В закрытом чате суперадмина звать по имени не нужно: на каждое сообщение
//! суперпользователя, и в нити тоже, отвечает он; сообщение сразу после его
//! вопроса — ответ на вопрос, даже если это не «ответ на сообщение».
//! Скиллы каталога он не читает: их правит любой участник, и это был бы путь к
//! кластеру. Его инструменты и удаление данных — `runtime/superadmin.rs`.
//!
//! Своё сообщение X своего агента не вызывает, шаги (`kind='step'`) — никого;
//! одно сообщение может вызвать нескольких агентов. Сообщения агентов вызывают
//! других агентов так же, как сообщения людей. Инструмент `start_thread`
//! (нативный режим) начинает нить от сообщения-триггера от имени X — ответы в
//! ней снова вызывают агента.
//!
//! Переписки ограничены: глубина нитей (`AGA_MAX_THREAD_DEPTH`) и число
//! сообщений в нити (`AGA_MAX_THREAD_MESSAGES`), а везде, и в корневом чате, —
//! `AGA_MAX_AGENT_CHAIN` (20) сообщений агентов подряд: следующее агентское
//! никого не вызывает, пока не напишет человек (`ChatStore::agent_streak`).
//!
//! # Параллелизм
//!
//! События диспатчатся асинхронно (`tokio::spawn`): запуски чтение стрима не
//! блокируют. Сначала FIFO-мьютекс агента — один агент никогда не работает в
//! двух экземплярах, сколько бы раз его ни вызвали, — затем семафор общего
//! параллелизма (`MAX_CONCURRENT_AGENT_RUNS`). Порядок важен: запуск, ждущий
//! занятого агента, слот не держит, иначе сообщения одному занятому агенту
//! заняли бы все слоты. Разные агенты работают параллельно, в том числе на одной
//! станции: ни мьютексов станции, ни worktree-изоляции нет намеренно — другая
//! работа идёт на другой станции или в другой выданной папке. Повторная доставка
//! того же `message_id` агента не запускает (`RuntimeState::seen`).
//!
//! Живость процесса — heartbeat-файл (env `AGA_HEARTBEAT_FILE`,
//! `/tmp/aga-agent.alive`): liveness-проба k8s смотрит на его mtime. У
//! HTTP-сервера — `GET /healthz`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::Mutex as StdMutex;

use futures_util::{FutureExt, StreamExt};
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::Semaphore;

use crate::centrifuge::{parse_sse_event, CentrifugeClient};
use crate::chat::{
    is_common_address, mentioned_names, ChatStore, HIDDEN_ANSWER, KIND_STEP, USER_BOT, USER_HUMAN,
};
use crate::cluster::Cluster;
use crate::config::{Config, RoleConfig};
use crate::llm::LlmClient;
use crate::platform::{AgentDef, PlatformStore};
use crate::trace::TraceStore;

mod apps;
mod external;
mod job;
mod plans;
mod schedule;
mod settings;
mod stations;
mod superadmin;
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
/// чата конфиг не зависит: агент одинаков всюду, где отвечает. Суперадмину — без
/// скиллов: каталог правит любой участник.
pub async fn resolve_agent(
    store: &PlatformStore,
    agent: &AgentDef,
) -> Result<RoleConfig, sqlx::Error> {
    let prompt = if agent.is_superadmin {
        agent.description.clone()
    } else {
        store.agent_prompt(agent).await?
    };
    Ok(RoleConfig {
        prompt,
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
    /// Сообщения без обращения, которые ждут дежурного, по (дежурный, чат): все
    /// сразу забирает первый прогон, дождавшийся очереди.
    duty_waiting: StdMutex<HashMap<(i64, i64), Vec<i64>>>,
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

    fn wait_for_duty(&self, job: &Job) {
        let mut waiting = self.duty_waiting.lock().unwrap();
        let key = (job.author_id, job.chat_id);
        waiting.entry(key).or_default().extend(&job.asked);
    }

    /// Передать прогону дежурного всё, что накопилось в чате. false — его
    /// сообщение уже забрал другой прогон.
    fn take_waiting(&self, job: &mut Job) -> bool {
        let mut waiting = self.duty_waiting.lock().unwrap();
        let Some(asked) = waiting.remove(&(job.author_id, job.chat_id)) else {
            return false;
        };
        job.asked = asked;
        true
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
    /// Сообщения, на которые отвечает агент; последнее из них — последнее в
    /// контексте. Больше одного бывает только у дежурного.
    asked: Vec<i64>,
    /// Сообщение без обращения: отвечает дежурный.
    duty: bool,
    /// Сообщение по расписанию, чей это прогон: он кончится отчётом в чат. Ответ на
    /// вопрос, заданный по ходу, прогон продолжает.
    run: Option<i64>,
    /// Триггер — ответ на вопрос, согласен ли человек на вызов инструмента.
    consent: Option<Consent>,
}

impl Job {
    /// Последнее сообщение, на которое отвечает агент.
    fn trigger_id(&self) -> i64 {
        self.asked.iter().copied().max().unwrap_or_default()
    }

    /// Повод того, что агент пишет в чат (`ChatStore::set_trigger`): весь прогон по
    /// расписанию — от его запуска.
    fn cause(&self) -> i64 {
        self.run.unwrap_or_else(|| self.trigger_id())
    }

    fn caller(&self) -> Caller {
        Caller {
            user_id: self.author_id,
            chat_id: self.chat_id,
            trigger_id: self.trigger_id(),
        }
    }
}

/// За кого, где и по какому сообщению агент вызывает инструменты.
#[derive(Clone, Copy)]
struct Caller {
    /// Пользователь, которого обслуживает агент: правки — от его имени.
    user_id: i64,
    chat_id: i64,
    trigger_id: i64,
}

/// Ответ на вопрос о вызове: рантайм выполнит его сам, до прогона агента.
struct Consent {
    /// Задача, которая спросила: в её трассу пишется, чем кончилось.
    task_id: String,
    /// `{"name", "arguments"}`.
    call: Value,
    given: Given,
}

/// Что человек ответил на вопрос о вызове инструмента.
enum Given {
    /// «Да» удалению.
    Agreed,
    /// Что угодно, кроме «да».
    Refused,
    /// Ключ или пароль из защищённого поля.
    Secret(String),
    /// Поле закрыли без значения: ответили обычным сообщением.
    NoSecret,
}

/// Хранилища, с которыми работает рантайм, — те же, что у HTTP-сервера.
pub struct Stores {
    pub platform: PlatformStore,
    pub trace: TraceStore,
    pub chat: ChatStore,
    /// Репозитории проектов в ядре.
    pub git: crate::git_host::GitHost,
}

/// Чьи чаты обслуживает процесс.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serves {
    /// `aga agent`: чаты проектов.
    Projects,
    /// `aga superadmin`: закрытые чаты.
    Superadmin,
}

#[derive(Clone)]
pub struct AgentRuntime {
    serves: Serves,
    /// Открыт ли суперадмину весь кластер (`AGA_SUPERADMIN_CLUSTER`), а не только
    /// свой стенд. Держат границу права его учётки, это — подсказка модели.
    whole_cluster: bool,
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
            serves: Serves::Projects,
            whole_cluster: false,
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

    /// Рантайм суперадмина: чаты проекта кластера вместо остальных.
    pub fn for_superadmin(mut self, whole_cluster: bool) -> Self {
        self.serves = Serves::Superadmin;
        self.whole_cluster = whole_cluster;
        self
    }

    /// Обслуживает ли процесс закрытые чаты — и только их.
    fn serves_private(&self) -> bool {
        self.serves == Serves::Superadmin
    }

    /// Каналы для подписки: общий канал (туда публикуется каждое сообщение
    /// любого чата проекта и нити — упоминание `@X` может прийти откуда угодно),
    /// у суперадмина — канал закрытых чатов. Нет ни
    /// одного агента — слушать нечего. Выключенные агенты считаются: иначе
    /// после включения догрузка подняла бы всё, что накопилось с простоя.
    pub async fn listen_channels(&self) -> Result<Vec<String>, sqlx::Error> {
        if !self.platform.has_agents().await? {
            return Ok(Vec::new());
        }
        Ok(vec![if self.serves_private() {
            self.centrifuge.private_channel()
        } else {
            self.centrifuge.channel()
        }])
    }

    /// Главный цикл процесса: подписка на Centrifugo, разбор событий,
    /// переподключение при обрыве. Есть ли агенты, проверяется перед каждым
    /// подключением — первый подхватывается без рестарта.
    pub async fn run(&self) {
        // Сначала отметка: сообщения по расписанию приходят после неё.
        self.mark_start().await;
        // Прогоны прошлого процесса оборвались вместе с ним.
        if let Err(e) = self
            .trace_store
            .clear_agent_runs(self.serves_private())
            .await
        {
            tracing::warn!("agent runtime: старые отметки о прогонах не сняты: {e}");
        }
        tokio::join!(self.listen(), self.keep_schedule());
    }

    async fn listen(&self) {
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
        for job in jobs.iter().filter(|job| job.duty) {
            self.state.wait_for_duty(job);
        }
        let runs = jobs.into_iter().map(|mut job| async move {
            let lock = self.state.agent_lock(job.author_id);
            let _serial = lock.lock().await;
            let Ok(_permit) = self.permits.acquire().await else {
                return false;
            };
            if job.duty && !self.state.take_waiting(&mut job) {
                return false;
            }
            self.run_job(&job).await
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
        // Догрузка (`catch_up`) приносит сообщения всех чатов, не только своего канала.
        if self.chat_store.is_private(msg.chat_id).await != self.serves_private() {
            return Vec::new();
        }
        if msg.scheduled {
            return self.scheduled_job(&msg).await.into_iter().collect();
        }
        if msg.origin == "agent" && self.chat_store.is_run_log(&msg).await.unwrap_or(false) {
            return Vec::new();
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
        if let Some(parent) = self.answered_message(&msg).await {
            if let Some(answer) = self.route_answer(&msg, parent).await {
                jobs.push(answer);
            }
        }
        // Кого спрашивают: упомянутые пользователи с привязанным агентом.
        let to_people = msg.is_to_people();
        let mut asked = self.mentioned(&msg, to_people).await;
        if !to_people {
            asked.extend(self.asked_without_name(&msg).await);
            if jobs.is_empty() && asked.is_empty() {
                jobs.extend(self.unaddressed(&msg).await);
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
                    asked: vec![msg.id],
                    duty: false,
                    run: None,
                    consent: None,
                });
            }
        }
        jobs
    }

    /// Участники чата, названные в сообщении по имени; рядом с `@team` и `@here`
    /// (`to_people`) — только боты.
    async fn mentioned(&self, msg: &crate::chat::Message, to_people: bool) -> Vec<i64> {
        let mut users = Vec::new();
        for name in mentioned_names(&msg.addressed_text()) {
            if is_common_address(&name) {
                continue;
            }
            let Ok(Some(user)) = self.chat_store.find_user_by_name(&name).await else {
                continue;
            };
            // Суперадмина в закрытый чат звать не нужно (`access::answering_agent`).
            let here = self.serves_private()
                || matches!(
                    self.chat_store.is_member(msg.chat_id, user.id).await,
                    Ok(true)
                );
            if here && (!to_people || user.kind == USER_BOT) {
                users.push(user.id);
            }
        }
        users
    }

    /// Кого сообщение спрашивает, даже не называя по имени.
    async fn asked_without_name(&self, msg: &crate::chat::Message) -> Vec<i64> {
        let mut users = Vec::new();
        // В закрытом чате, кроме суперадмина, спрашивать некого.
        if self.serves_private() {
            if let Ok(Some(agent)) = self.platform.superadmin().await {
                users.push(agent.user_id);
            }
        }
        // Нить, начатая пользователем X, — X реагирует на каждое сообщение в ней.
        if let Ok(Some(chat)) = self.chat_store.get_chat(msg.chat_id).await {
            if chat.start_message_id.is_some() {
                users.push(chat.created_by_id);
            }
        }
        // Ответ на сообщение агента с файлом — замечание к его работе.
        users.extend(self.answered_file_author(msg).await);
        users
    }

    /// Кто возьмёт сообщение без обращения в чате проекта: сразу после вопроса
    /// агента — тот, кто спросил, иначе дежурный. Реплику агента и ответ другому
    /// человеку не берёт никто. В нити обращение есть всегда — к тому, кто её начал.
    async fn unaddressed(&self, msg: &crate::chat::Message) -> Option<Job> {
        if msg.origin == "agent" {
            return None;
        }
        let chat = self.chat_store.get_chat(msg.chat_id).await.ok()??;
        if let Some(parent) = msg.parent_id {
            let parent = self.chat_store.get_message(parent).await.ok()??;
            let author = self.chat_store.get_user(parent.author_id).await.ok()??;
            if author.kind == USER_HUMAN && author.id != msg.author_id {
                return None;
            }
        } else {
            let previous = self.chat_store.previous_message(chat.id, msg.id).await;
            if let Some(question) = previous.ok().flatten() {
                if let Some(answer) = self.route_answer(msg, question).await {
                    return Some(answer);
                }
            }
        }
        let (chats, platform) = (&self.chat_store, &self.platform);
        let agent = crate::access::duty_agent(chats, platform, &chat, msg.author_id).await?;
        Some(Job {
            chat_id: chat.id,
            author_id: agent.user_id,
            agent,
            asked: vec![msg.id],
            duty: true,
            run: None,
            consent: None,
        })
    }

    /// На какое сообщение отвечает `msg`: в закрытом чате собеседников двое, и
    /// реплика сразу после вопроса — ответ на него, если она не для людей.
    async fn answered_message(&self, msg: &crate::chat::Message) -> Option<i64> {
        if msg.parent_id.is_some() || !self.serves_private() || msg.is_to_people() {
            return msg.parent_id;
        }
        let previous = self.chat_store.previous_message(msg.chat_id, msg.id).await;
        previous.ok().flatten()
    }

    /// Чей агент прислал файл, если `msg` отвечает на сообщение с ним.
    async fn answered_file_author(&self, msg: &crate::chat::Message) -> Option<i64> {
        let parent = self.chat_store.get_message(msg.parent_id?).await.ok()??;
        (parent.origin == "agent" && !parent.files.is_empty()).then_some(parent.author_id)
    }

    /// Агент пользователя, который ответит автору `asker` в этом чате.
    async fn answering_agent(&self, user_id: i64, chat_id: i64, asker: i64) -> Option<AgentDef> {
        let (chats, platform) = (&self.chat_store, &self.platform);
        crate::access::answering_agent(chats, platform, user_id, chat_id, asker).await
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
        let call = self.trace_store.confirmation(&req.id).await.ok()?;
        // Согласие даёт человек, а не агент, который пишет от его имени.
        if call.is_some() && msg.origin == "agent" {
            return None;
        }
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
        let consent = match call {
            Some(call) => Some(Consent {
                given: self.given(&req.id, &msg.body).await,
                task_id: req.task_id,
                call,
            }),
            None => None,
        };
        Some(Job {
            chat_id: msg.chat_id,
            // Ответ агента — от его имени (связанного пользователя), реплику
            // мог написать любой участник.
            author_id: question.author_id,
            agent,
            asked: vec![msg.id],
            duty: false,
            run: self.chat_store.run_of(question.id).await.ok().flatten(),
            consent,
        })
    }

    /// Что ответили на вопрос о вызове инструмента сообщением `answer`.
    async fn given(&self, request_id: &str, answer: &str) -> Given {
        match self.trace_store.take_secret(request_id).await {
            // Значение могло лечь под вопрос одновременно с отказом другого админа, а
            // дают его только звёздочки.
            Ok(Some(Some(value))) if answer == HIDDEN_ANSWER => Given::Secret(value),
            Ok(Some(_)) => Given::NoSecret,
            Ok(None) if superadmin::agrees(answer) => Given::Agreed,
            Ok(None) => Given::Refused,
            Err(e) => {
                tracing::error!("runtime: ответ на вопрос о вызове не прочитан: {e}");
                Given::Refused
            }
        }
    }

    /// Прогон с отметкой «работает»: она стоит, пока агент занят, и снимается
    /// при любом исходе, даже при панике, — иначе чат показывал бы работу вечно.
    async fn run_job(&self, job: &Job) -> bool {
        let events = &self.centrifuge;
        let run = self
            .trace_store
            .start_agent_run(job.chat_id, job.author_id)
            .await;
        let chats = &self.chat_store;
        events
            .publish_lifecycle(chats, "agent_started", job.chat_id)
            .await;
        let result = std::panic::AssertUnwindSafe(self.perform_job(job))
            .catch_unwind()
            .await;
        if let Some(scheduled) = job.run {
            let report = match &result {
                Ok(Ok(answer)) => answer.clone(),
                Ok(Err(reason)) => Some(format!("Прогон сорвался: {reason}")),
                Err(_) => Some("Прогон сорвался: внутренняя ошибка aga".to_string()),
            };
            self.end_run(scheduled, report.as_deref()).await;
        }
        match run {
            Ok(id) => {
                if let Err(e) = self.trace_store.finish_agent_run(id).await {
                    tracing::warn!("runtime: отметка о прогоне не снята: {e}");
                }
            }
            Err(e) => tracing::warn!("runtime: отметка о прогоне не поставлена: {e}"),
        }
        events
            .publish_lifecycle(chats, "agent_finished", job.chat_id)
            .await;
        match result {
            Ok(done) => done.is_ok(),
            Err(panic) => std::panic::resume_unwind(panic),
        }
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

    /// Адрес ядра, как его видят станции: с ним команды агента получают
    /// доступ к git проектов в ядре (`AGA_STATION_CORE_URL`).
    pub fn with_station_core_url(mut self, url: Option<String>) -> Self {
        self.station_core_url = url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());
        self
    }
}

/// Точка входа режимов `aga agent` и `aga superadmin`: конфиг, БД, подписка.
/// SSO/JWKS не нужны — процесс серверный, HTTP не раздаёт.
pub async fn agent_main(db_path: &str, serves: Serves) -> Result<(), Box<dyn std::error::Error>> {
    let private = serves == Serves::Superadmin;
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
    match trace_store.interrupt_running_tasks(private).await {
        Ok(0) => {}
        Ok(n) => tracing::warn!("aga agent: {n} задач прошлого запуска отмечены interrupted"),
        Err(e) => tracing::warn!("aga agent: не удалось отметить прерванные задачи: {e}"),
    }
    // Доступы команд прошлого процесса к ядру отзываются: эти команды уже
    // не идут.
    if let Err(e) = chat_store.revoke_station_tokens(private).await {
        tracing::warn!("aga agent: доступы прошлых команд не отозваны: {e}");
    }
    if private {
        if let Err(e) = chat_store.revoke_passes().await {
            tracing::warn!("aga superadmin: прошлые пропуска в API не отозваны: {e}");
        }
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
    let runtime = match serves {
        Serves::Projects => runtime,
        Serves::Superadmin => {
            let whole = std::env::var("AGA_SUPERADMIN_CLUSTER");
            runtime.for_superadmin(whole.is_ok_and(|v| v.trim() == "1"))
        }
    };
    tracing::info!("aga agent: рантайм запущен ({serves:?}), HTTP-сервер не поднят");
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
