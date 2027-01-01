//! Планы проекта — инструменты любого агента и суперадмина (для проекта
//! кластера): `plans`, `create_plan`, `update_plan`, `close_plan`, `reopen_plan`.
//! Когда их вызывать, говорит общая инструкция (`prompts/`).
//!
//! План — у проекта чата, где работает агент: из другого чата того же проекта он
//! его дополняет, чужого не видит. Кто попросил, выясняет рантайм, а не модель:
//! по сообщению, которое вызвало агента (`ChatStore::request_of`), — и для
//! просьбы, которую передали боты. Ссылка у пункта — на само это сообщение: там
//! и шла работа, пусть и в нити.
//!
//! Открытые планы чата целиком и названия остальных открытых планов проекта — в
//! заметке на прогон (`plans_note`): обсуждение, из которого план вырос, к этому
//! времени может не поместиться в контекст.
//!
//! О правке узнают чаты, где план показан, — событием `plan_changed`. Агентов оно
//! не зовёт.

use serde_json::{json, Value};

use super::stations::required;
use super::{AgentRuntime, Caller};
use crate::agent::BoxError;
use crate::platform::{Actor, Plan, PlanChanges, PlanError, PlanFilter, PlanState, Request};
use crate::workstation::tool;

pub(super) const PLAN_TOOLS: &[&str] = &[
    "plans",
    "create_plan",
    "update_plan",
    "close_plan",
    "reopen_plan",
];

/// Сколько закрытых планов показывает `plans`: последние.
const CLOSED_SHOWN: usize = 20;

pub(super) fn plan_tool_specs() -> Vec<Value> {
    let plan = json!({"type": "integer", "description": "Номер плана"});
    let texts =
        |about: &str| json!({"type": "array", "items": {"type": "string"}, "description": about});
    let items =
        |about: &str| json!({"type": "array", "items": {"type": "integer"}, "description": about});
    vec![
        tool(
            "plans",
            "Планы проекта: открытые — с пунктами и их номерами, закрытые — названиями. С plan — \
             один план целиком, и закрытый тоже.",
            json!({"plan": plan}),
            &[],
        ),
        tool(
            "create_plan",
            "Создать план: о чём договорились в чате, пунктами. Кто попросил и из какого он чата, \
             aga запишет сама.",
            json!({
                "title": {"type": "string", "description": "Короткое название словами людей"},
                "items": texts("Пункты: что должно получиться, по одному результату в каждом")
            }),
            &["title", "items"],
        ),
        tool(
            "update_plan",
            "Изменить пункты открытого плана: добавить, исправить текст, убрать, отметить \
             сделанными. Номера пунктов — в самом плане.",
            json!({
                "plan": plan,
                "add": texts("Новые пункты"),
                "change": {
                    "type": "array",
                    "description": "Пункты с новым текстом",
                    "items": {
                        "type": "object",
                        "properties": {
                            "item": {"type": "integer", "description": "Номер пункта"},
                            "text": {"type": "string", "description": "Новый текст"}
                        },
                        "required": ["item", "text"]
                    }
                },
                "remove": items("Номера пунктов, от которых отказались"),
                "done": items("Номера сделанных пунктов"),
                "undone": items("Номера пунктов, которые оказались не сделаны")
            }),
            &["plan"],
        ),
        tool(
            "close_plan",
            "Закрыть план: сделан (done) или отменён (cancelled). Неотмеченные пункты не мешают.",
            json!({
                "plan": plan,
                "result": {"type": "string", "enum": ["done", "cancelled"]}
            }),
            &["plan", "result"],
        ),
        tool(
            "reopen_plan",
            "Снова открыть закрытый план; отметки у пунктов остаются.",
            json!({"plan": plan}),
            &["plan"],
        ),
    ]
}

/// Число из вызова: модель пишет его и строкой.
pub(super) fn number(value: &Value) -> Option<i64> {
    let text = value.as_str().map(|s| s.trim().trim_start_matches('#'));
    value.as_i64().or_else(|| text?.parse().ok())
}

/// Список из вызова, где каждое значение разобрано `parse`; не передан — пустой.
pub(super) fn list<T>(
    args: &Value,
    name: &str,
    what: &str,
    parse: impl Fn(&Value) -> Option<T>,
) -> Result<Vec<T>, String> {
    let wrong = || format!("{name}: нужен список — {what}");
    match &args[name] {
        Value::Null => Ok(vec![]),
        Value::Array(values) => {
            let parsed: Option<Vec<T>> = values.iter().map(parse).collect();
            parsed.ok_or_else(wrong)
        }
        _ => Err(wrong()),
    }
}

/// Непустой текст пункта.
pub(super) fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn changes(args: &Value) -> Result<PlanChanges, String> {
    let numbers = |name| list(args, name, "номера пунктов", number);
    Ok(PlanChanges {
        add: list(args, "add", "тексты пунктов", text)?,
        change: list(args, "change", "{item, text}", |v| {
            Some((number(&v["item"])?, text(&v["text"])?))
        })?,
        remove: numbers("remove")?,
        done: numbers("done")?,
        undone: numbers("undone")?,
    })
}

/// Строка плана: номер, название, состояние и сколько сделано.
fn headline(plan: &Plan) -> String {
    let state = match (plan.row.state, &plan.row.cancelled_by) {
        (PlanState::Open, _) => "открыт".to_string(),
        (PlanState::Done, _) => "сделан".to_string(),
        (PlanState::Cancelled, None) => "отменён".to_string(),
        (PlanState::Cancelled, Some(name)) => format!("отменил человек ({name})"),
    };
    let done = plan.items.iter().filter(|i| i.done).count();
    format!(
        "План #{} «{}» — {state}, сделано {done} из {}",
        plan.row.id,
        plan.row.title,
        plan.items.len()
    )
}

fn in_full(plan: &Plan) -> String {
    let mut lines = vec![headline(plan)];
    for item in &plan.items {
        let mark = if item.done { "x" } else { " " };
        lines.push(format!("  [{mark}] {}. {}", item.id, item.text));
    }
    lines.join("\n")
}

fn joined(plans: &[Plan], line: fn(&Plan) -> String) -> String {
    plans.iter().map(line).collect::<Vec<_>>().join("\n")
}

impl AgentRuntime {
    /// Вызов одного из `PLAN_TOOLS`.
    pub(super) async fn plan_call(
        &self,
        caller: Caller,
        tool: &str,
        args: &Value,
    ) -> Result<String, BoxError> {
        let project = self.chat_project(caller.chat_id).await?;
        let plan = match number(&args["plan"]) {
            Some(id) => Some(self.project_plan(project.id, id).await?),
            None => None,
        };
        if tool == "plans" {
            return match plan {
                Some(plan) => Ok(in_full(&plan)),
                None => self.list_plans(project.id).await,
            };
        }
        if project.frozen {
            let reason = "заморожен: его планы не меняются";
            return Err(format!("проект «{}» {reason}", project.name).into());
        }
        let request = self.request(caller).await?;
        let name = self.user_name(caller.user_id).await;
        let agent = Actor {
            id: caller.user_id,
            name: &name,
        };
        let store = &self.platform;
        let id = if tool == "create_plan" {
            let title = required(args, "title", "название плана")?;
            let items = list(args, "items", "тексты пунктов", text)?;
            if items.is_empty() {
                return Err("нужен хотя бы один пункт (items)".into());
            }
            let created = store.create_plan(project.id, title, &items, agent, &request);
            created.await?
        } else {
            let plan = plan.ok_or("нужен аргумент plan (номер плана)")?;
            let id = plan.row.id;
            let changed = match tool {
                "update_plan" => {
                    store
                        .change_plan(id, &changes(args)?, agent, &request)
                        .await
                }
                "close_plan" => {
                    let done = match required(args, "result", "done или cancelled")? {
                        "done" => true,
                        "cancelled" => false,
                        other => return Err(format!("result `{other}`: done или cancelled").into()),
                    };
                    store.close_plan(id, done, agent, Some(&request)).await
                }
                _ => store.reopen_plan(id, agent, &request).await,
            };
            match changed {
                Err(PlanError::Closed) => return Err(self.closed(id).await?.into()),
                changed => changed?,
            }
            id
        };
        let events = &self.centrifuge;
        events.publish_plan(&self.chat_store, store, id).await?;
        Ok(in_full(&self.project_plan(project.id, id).await?))
    }

    /// Планы проекта для модели.
    async fn list_plans(&self, project: i64) -> Result<String, BoxError> {
        let filter = PlanFilter {
            project: Some(project),
            ..Default::default()
        };
        let mut open = self.platform.plans(filter).await?;
        let first_closed = open.iter().position(|p| p.row.state != PlanState::Open);
        let mut closed = open.split_off(first_closed.unwrap_or(open.len()));
        closed.truncate(CLOSED_SHOWN);
        let mut parts = vec![match open.is_empty() {
            true => "Открытых планов у проекта нет.".to_string(),
            false => joined(&open, in_full),
        }];
        if !closed.is_empty() {
            parts.push(format!("Закрытые:\n{}", joined(&closed, headline)));
        }
        Ok(parts.join("\n"))
    }

    /// План проекта по номеру из вызова: чужого для агента нет.
    async fn project_plan(&self, project: i64, id: i64) -> Result<Plan, BoxError> {
        let plan = self.platform.plan(id).await?;
        let plan = plan.filter(|p| p.row.project_id == project);
        plan.ok_or_else(|| format!("плана #{id} в этом проекте нет (список — plans)").into())
    }

    /// Отказ правки закрытого плана: чем он кончился и что с этим делать.
    async fn closed(&self, id: i64) -> Result<String, BoxError> {
        let plan = self.platform.plan(id).await?.ok_or("плана нет")?;
        let advice = match plan.row.cancelled_by {
            Some(_) => "Без просьбы человека его не открывай и работу по нему не продолжай",
            None => "Снова открыть — `reopen_plan`",
        };
        Ok(format!(
            "{}: закрытый план не меняется. {advice}.",
            headline(&plan)
        ))
    }

    /// Чья это просьба: человек, который её написал, и сообщение, вызвавшее агента.
    async fn request(&self, caller: Caller) -> Result<Request, BoxError> {
        let chats = &self.chat_store;
        let asked = match chats.request_of(caller.trigger_id).await? {
            Some(message) => message,
            // Человека в цепочке нет — называем того, кто позвал.
            None => {
                let trigger = chats.get_message(caller.trigger_id).await?;
                trigger.ok_or("сообщения с просьбой уже нет")?
            }
        };
        Ok(Request {
            asked_by_name: self.user_name(asked.author_id).await,
            asked_at: asked.created_at,
            chat_id: caller.chat_id,
            message_id: caller.trigger_id,
        })
    }

    /// Заметка на прогон об открытых планах; нет их — None.
    pub(super) async fn plans_note(&self, chat_id: i64) -> Option<String> {
        match self.open_plans(chat_id).await {
            Ok(note) => note,
            Err(e) => {
                tracing::warn!("runtime: планы для агента: {e}");
                None
            }
        }
    }

    async fn open_plans(&self, chat_id: i64) -> Result<Option<String>, BoxError> {
        let project = self.chat_project(chat_id).await?;
        let chat = self.chat_store.get_chat(chat_id).await?;
        let open = PlanFilter {
            project: Some(project.id),
            state: Some(PlanState::Open),
            ..Default::default()
        };
        let of_chat = PlanFilter {
            chat: chat.map(|c| c.root_id),
            ..open
        };
        let here = self.platform.plans(of_chat).await?;
        let mut others = self.platform.plans(open).await?;
        others.retain(|p| here.iter().all(|h| h.row.id != p.row.id));
        let mut parts = Vec::new();
        if !here.is_empty() {
            parts.push(format!(
                "Открытые планы этого чата:\n{}",
                joined(&here, in_full)
            ));
        }
        if !others.is_empty() {
            let others = joined(&others, headline);
            parts.push(format!("Другие открытые планы проекта:\n{others}"));
        }
        Ok((!parts.is_empty()).then(|| parts.join("\n")))
    }
}
