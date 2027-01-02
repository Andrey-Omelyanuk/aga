//! Описания инструментов настроек для модели.

use serde_json::{json, Map, Value};

use super::lists::LISTS;
use crate::workstation::tool;

/// `PROJECT_TOOLS` в чате проекта: меняют только его, поэтому имени проекта в вызове нет.
pub(in crate::runtime) fn project_tool_specs() -> Vec<Value> {
    let text = |about: &str| json!({"type": "string", "description": about});
    vec![
        tool(
            "set_variable",
            "Только бот-админ: задать переменную проекта этого чата. Её значение видят все; ключи \
             и пароли — set_secret. На станции она попадёт, когда передашь её \
             (apply_station_variable).",
            json!({"name": text("ИМЯ_ПЕРЕМЕННОЙ"), "value": text("Значение")}),
            &["name", "value"],
        ),
        tool(
            "set_secret",
            "Только бот-админ: задать секрет проекта этого чата, если об этом просит админ. \
             Значение aga сама попросит у него в защищённом поле: в чат его писать не нужно.",
            json!({"name": text("ИМЯ_СЕКРЕТА")}),
            &["name"],
        ),
    ]
}

pub(in crate::runtime) fn settings_tool_specs() -> Vec<Value> {
    let text = |about: &str| json!({"type": "string", "description": about});
    let flag = |about: &str| json!({"type": "boolean", "description": about});
    let number = |about: &str| json!({"type": "integer", "description": about});
    let names =
        |about: &str| json!({"type": "array", "items": {"type": "string"}, "description": about});
    let key = flag(
        "true — задать или заменить ключ: aga сама попросит его у человека в защищённом поле. \
         Сам ключ сюда не пиши",
    );
    let team = text("Имя команды");
    let project = text("Имя проекта");
    let agent = Map::from_iter([
        ("rules".to_string(), text("Правила: кто он и что делает")),
        (
            "llm".to_string(),
            text("Имя подключения к LLM; пустая строка — подключение по умолчанию"),
        ),
        (
            "skills".to_string(),
            names("Скиллы каталога по именам — весь список целиком"),
        ),
        (
            "mcp_servers".to_string(),
            names("MCP-серверы каталога по именам — весь список целиком"),
        ),
        (
            "max_iterations".to_string(),
            number("Сколько шагов ему можно на одну задачу"),
        ),
    ]);
    let duty = flag("Дежурный: отвечает в чатах на сообщения без обращения (только бот)");
    let mut new_bot = agent.clone();
    new_bot.extend([
        ("name".to_string(), text("Имя без пробелов: по нему зовут")),
        ("teams".to_string(), names("Команды, в которые он войдёт")),
        ("duty".to_string(), duty.clone()),
    ]);
    let mut bot = agent;
    bot.insert("bot".to_string(), text("Имя бота"));
    vec![
        tool(
            "list_aga",
            "Что сейчас есть в aga. users с name — настройки и правила одного; variables и chats — \
             одного проекта (project); voices — голоса локальные или подключения name.",
            json!({
                "what": text(LISTS),
                "name": text("Одна запись вместо всего списка"),
                "project": project
            }),
            &["what"],
        ),
        tool(
            "create_team",
            "Создать команду. Тот, кто просит, войдёт в неё сам.",
            json!({"name": text("Имя новой команды"), "members": names("Кто ещё в ней: люди и боты")}),
            &["name"],
        ),
        tool(
            "change_team",
            "Переименовать команду, добавить в неё людей и ботов или убрать их.",
            json!({
                "team": team,
                "name": text("Новое имя"),
                "add": names("Кого добавить"),
                "remove": names("Кого убрать")
            }),
            &["team"],
        ),
        tool(
            "create_project",
            "Создать проект с командой. В ответе — ссылка на него.",
            json!({
                "name": text("Имя нового проекта"),
                "team": team,
                "git": flag("true — завести git в ядре: он нужен, если в проекте будет код")
            }),
            &["name", "team"],
        ),
        tool(
            "change_project",
            "Изменить проект: имя, команды, git, заморозку. Удаления проектов нет — их замораживают.",
            json!({
                "project": project,
                "name": text("Новое имя"),
                "add_teams": names("Какие команды добавить"),
                "remove_teams": names("Какие команды убрать; последнюю нельзя"),
                "git": flag("true — завести git, если его ещё нет"),
                "frozen": flag("true — заморозить: только читать; false — разморозить")
            }),
            &["project"],
        ),
        tool(
            "set_project_external",
            "Задать адрес оригинала (внешнего git) проекта и ключ к нему.",
            json!({"project": project, "url": text("Адрес без паролей и токенов"), "key": key}),
            &["project"],
        ),
        tool(
            "set_variable",
            "Задать переменную окружения проекта. Её значение видят все; ключи и пароли — set_secret.",
            json!({"project": project, "name": text("ИМЯ_ПЕРЕМЕННОЙ"), "value": text("Значение")}),
            &["project", "name", "value"],
        ),
        tool(
            "set_secret",
            "Задать секрет проекта. Значение aga сама попросит у человека в защищённом поле.",
            json!({"project": project, "name": text("ИМЯ_СЕКРЕТА")}),
            &["project", "name"],
        ),
        tool(
            "create_bot",
            "Завести бота с агентом и добавить его в команды.",
            Value::Object(new_bot),
            &["name", "rules"],
        ),
        tool(
            "change_bot",
            "Изменить настройки агента бота; чего в вызове нет, остаётся прежним. Сначала \
             посмотри их: list_aga, what: users, name.",
            Value::Object(bot),
            &["bot"],
        ),
        tool(
            "set_agent",
            "Дежурство агента и выключатель. Агента человека можно выключить, но не включить и не \
             настроить: это делает он сам.",
            json!({
                "user": text("Чей агент: имя бота или человека"),
                "enabled": flag("Включён ли агент"),
                "duty": duty
            }),
            &["user"],
        ),
        tool(
            "create_person",
            "Завести человека, который входит по логину и паролю. Пароль aga сама попросит в \
             защищённом поле.",
            json!({
                "name": text("Логин без пробелов"),
                "admin": flag("true — админ aga (суперпользователь), иначе участник")
            }),
            &["name"],
        ),
        tool(
            "set_password",
            "Сменить человеку пароль. Новый aga сама попросит в защищённом поле.",
            json!({"user": text("Имя человека")}),
            &["user"],
        ),
        tool(
            "set_user_active",
            "Деактивировать человека или бота (читает, но не пишет, агент молчит) или вернуть.",
            json!({"user": text("Имя"), "active": flag("false — деактивировать, true — вернуть")}),
            &["user", "active"],
        ),
        tool(
            "unban_user",
            "Снять бан: человек несколько раз подряд ошибся паролем, и вход ему закрыт. Пароль \
             остаётся прежним; забыл его — set_password снимет бан тоже.",
            json!({"user": text("Имя человека")}),
            &["user"],
        ),
        tool(
            "set_llm",
            "Добавить подключение к LLM или изменить то, что есть под этим именем. Новому нужны \
             url и model.",
            json!({
                "name": text("Имя подключения"),
                "new_name": text("Новое имя"),
                "url": text("Адрес OpenAI-совместимого API, обычно кончается на /v1"),
                "model": text("Модель"),
                "key": key,
                "native_tools": flag("Умеет ли модель вызывать инструменты; по умолчанию true"),
                "max_tokens": number("Предел длины ответа вместе с рассуждениями, токенов; не задан — сколько может модель"),
                "temperature": {"type": "number", "description": "От 0 до 2"}
            }),
            &["name"],
        ),
        tool(
            "choose_llm",
            "Выбрать подключение: default — для агентов без своего, speech — расшифровывает \
             голос, narrator — озвучивает ответы. Без llm: default — снять выбор, speech и \
             narrator — локальные.",
            json!({
                "purpose": text("default, speech или narrator"),
                "llm": text("Имя подключения"),
                "voice": text("Голос для narrator; список — list_aga, what: voices")
            }),
            &["purpose"],
        ),
        tool(
            "set_mcp_server",
            "Добавить MCP-сервер в каталог или изменить тот, что есть под этим именем.",
            json!({
                "name": text("Имя сервера"),
                "new_name": text("Новое имя"),
                "url": text("Адрес http-сервера"),
                "command": text("Или команда stdio-сервера: он запускается на станции агента"),
                "key": key
            }),
            &["name"],
        ),
        tool(
            "archive_chat",
            "Убрать чат любого проекта в архив или вернуть оттуда. Кроме чата, где тебя просят.",
            json!({
                "chat": text("Номер чата или ссылка на него; список — list_aga, what: chats"),
                "archived": flag("true — в архив, false — вернуть")
            }),
            &["chat", "archived"],
        ),
        tool(
            "delete_from_aga",
            "Удалить переменную или секрет проекта, адрес и ключ его оригинала, подключение к \
             LLM, MCP-сервер или чат. Начнётся только после согласия суперпользователя: вопрос ему \
             задаст aga.",
            json!({
                "kind": text("variable, secret, external_repo, llm, mcp_server или chat"),
                "name": text("Имя переменной, секрета, подключения или сервера"),
                "project": text("Проект — для variable, secret и external_repo"),
                "chat": text("Номер чата или ссылка — для chat")
            }),
            &["kind"],
        ),
    ]
}
