//! # Какие станции есть
//!
//! Станции поднимает и удаляет владелец кластера командами стенда (`infra/k8s/stand.sh`),
//! а aga их только находит: раз в `EVERY_SECS` HTTP-сервер спрашивает у кластера поды
//! станций и записывает новые — ничьими (`ChatStore::adopt_station`). Команде станцию
//! выделяет бот-админ, пока она ничья, на ней не работает ни один агент.
//!
//! Под пропал — станция в списке остаётся: он мог перезапускаться, а вместе с записью
//! ушли бы её команда, описание и выданные папки. Убирает станцию из списка команда
//! стенда, которая её удалила (`aga forget-station`).

use std::time::Duration;

use serde_json::Value;

use crate::agent::BoxError;
use crate::chat::ChatStore;
use crate::cluster::Cluster;
use crate::platform::{Actor, PlatformStore, ProjectAction};

const EVERY_SECS: u64 = 15;

/// От чьего имени в истории проекта снятие публикации: удалённая станция пропадает
/// по команде стенда, а пользователя aga у того, кто её дал, нет.
const CLUSTER_OWNER: Actor<'static> = Actor {
    id: 0,
    name: "владелец кластера",
};

/// Следить за станциями, пока работает процесс.
pub async fn keep(cluster: Cluster, chats: ChatStore) {
    let mut tick = tokio::time::interval(Duration::from_secs(EVERY_SECS));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_error = String::new();
    loop {
        tick.tick().await;
        let error = match refresh(&cluster, &chats).await {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
        // Без кластера (`make run`) ответ один и тот же каждый раз — в журнал он идёт однажды.
        if !error.is_empty() && error != last_error {
            tracing::warn!("список станций не обновлён: {error}");
        }
        last_error = error;
    }
}

/// Записать станции, поды которых сейчас готовы.
pub async fn refresh(cluster: &Cluster, chats: &ChatStore) -> Result<(), BoxError> {
    let pods = ["get", "pods", "-l", "app=aga-workstation", "-o", "json"];
    let pods = serde_json::from_str(&cluster.kubectl(&pods).await?)?;
    for (id, pod) in ready(&pods) {
        chats.adopt_station(id, &pod).await?;
    }
    Ok(())
}

/// Номера и поды готовых станций. Удаляемый под ещё отвечает «готов», но записывать
/// его уже поздно: команда стенда следом просит станцию забыть.
fn ready(pods: &Value) -> Vec<(i64, String)> {
    let Some(pods) = pods["items"].as_array() else {
        return Vec::new();
    };
    let is_ready = |pod: &Value| {
        let conditions = pod["status"]["conditions"].as_array();
        conditions.is_some_and(|all| {
            all.iter()
                .any(|c| c["type"] == "Ready" && c["status"] == "True")
        })
    };
    pods.iter()
        .filter(|pod| pod["metadata"]["deletionTimestamp"].is_null() && is_ready(pod))
        .filter_map(|pod| {
            let name = pod["metadata"]["name"].as_str()?;
            Some((station_id(name)?, name.to_string()))
        })
        .collect()
}

/// Номер станции по её поду: `ws-2` — из набора стенда, `ws-4-0` — из своего.
fn station_id(pod: &str) -> Option<i64> {
    let number = pod.strip_prefix("ws-")?;
    number.strip_suffix("-0").unwrap_or(number).parse().ok()
}

/// Забыть удалённую станцию вместе с её командой, папками и публикациями: ссылки вели
/// бы в никуда. Возвращает, что сделано.
pub async fn forget(
    platform: &PlatformStore,
    chats: &ChatStore,
    handle: &str,
) -> Result<String, BoxError> {
    let Some(ws) = chats.find_workstation(handle).await? else {
        return Ok(format!("Станции {handle} в aga уже нет."));
    };
    for app in platform.unpublish_station(ws.id).await? {
        let detail = format!("{} (ws-{}:{})", app.name, ws.id, app.port);
        let action = ProjectAction::AppUnpublished;
        platform
            .log_project(app.project_id, action, &detail, CLUSTER_OWNER)
            .await?;
    }
    chats.delete_workstation(ws.id).await?;
    Ok(format!("Станция ws-{} убрана из aga.", ws.id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::platform::Publication;
    use crate::testing::{human, temp_db, temp_path, ALICE};

    /// Ответ кластера о подах станций: имя и готов ли.
    pub(crate) fn pods(pods: &[(&str, bool)]) -> Value {
        let pods = pods.iter().map(|(name, is_ready)| {
            let status = if *is_ready { "True" } else { "False" };
            serde_json::json!({
                "metadata": {"name": name},
                "status": {"conditions": [
                    {"type": "PodScheduled", "status": "True"},
                    {"type": "Ready", "status": status}
                ]}
            })
        });
        serde_json::json!({ "items": Vec::from_iter(pods) })
    }

    struct Fixture {
        platform: PlatformStore,
        chats: ChatStore,
        cluster: Cluster,
    }

    async fn empty() -> Fixture {
        let db = temp_db();
        let dir = temp_path("kubectl");
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = Fixture {
            platform: PlatformStore::new(&db).await.unwrap(),
            chats: ChatStore::new(&db).await.unwrap(),
            cluster: Cluster {
                kubectl: dir.join("kubectl").to_string_lossy().into_owned(),
                namespace: "default".into(),
            },
        };
        fixture.in_cluster(&pods(&[]));
        fixture
    }

    impl Fixture {
        /// В кластере теперь эти поды; другой вопрос — ошибка.
        fn in_cluster(&self, pods: &Value) {
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in\n  \
                 *\"get pods -l app=aga-workstation -o json\") cat <<'PODS'\n{pods}\nPODS\n;;\n  \
                 *) exit 1 ;;\nesac\n"
            );
            std::fs::write(&self.cluster.kubectl, script).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(&self.cluster.kubectl, mode).unwrap();
        }

        async fn refresh(&self) -> Vec<(i64, String, Option<i64>)> {
            refresh(&self.cluster, &self.chats).await.unwrap();
            let all = self.chats.list_workstations().await.unwrap();
            let brief = all.into_iter().map(|ws| (ws.id, ws.pod, ws.team_id));
            brief.collect()
        }
    }

    #[tokio::test]
    async fn in_aga_without_test_set_stand_stations_are_listed() {
        let f = empty().await;
        assert!(f.refresh().await.is_empty());
        f.in_cluster(&pods(&[("ws-1", true), ("ws-2", true), ("ws-3", true)]));
        let listed = f.refresh().await;
        let expected = [1, 2, 3].map(|n| (n, format!("ws-{n}"), None));
        assert_eq!(listed, expected);
        // Имя ей даёт номер, описание появится потом.
        let first = f.chats.get_workstation(1).await.unwrap().unwrap();
        assert_eq!(
            (first.name.as_str(), first.state.as_str()),
            ("ws-1", "ready")
        );
    }

    #[tokio::test]
    async fn new_station_appears_in_list_by_itself_belonging_to_nobody() {
        let f = empty().await;
        f.in_cluster(&pods(&[("ws-1", true)]));
        f.refresh().await;
        let team = f.platform.create_team("team", ALICE).await.unwrap();
        f.chats.set_station_team(1, team).await.unwrap();
        // Пока она поднимается, работать на ней нельзя — в списке её нет.
        f.in_cluster(&pods(&[("ws-1", true), ("ws-4-0", false)]));
        assert_eq!(f.refresh().await.len(), 1);
        f.in_cluster(&pods(&[("ws-1", true), ("ws-4-0", true)]));
        let listed = f.refresh().await;
        assert_eq!(
            listed,
            [
                (1, "ws-1".to_string(), Some(team)),
                (4, "ws-4-0".to_string(), None)
            ]
        );
    }

    #[tokio::test]
    async fn station_stays_in_list_while_its_pod_restarts() {
        let f = empty().await;
        f.in_cluster(&pods(&[("ws-1", true)]));
        f.refresh().await;
        let team = f.platform.create_team("team", ALICE).await.unwrap();
        f.chats.set_station_team(1, team).await.unwrap();
        f.chats.describe_workstation(1, "node 22").await.unwrap();
        for now in [pods(&[]), pods(&[("ws-1", false)]), pods(&[("ws-1", true)])] {
            f.in_cluster(&now);
            assert_eq!(f.refresh().await, [(1, "ws-1".to_string(), Some(team))]);
        }
        let ws = f.chats.get_workstation(1).await.unwrap().unwrap();
        assert_eq!(ws.description, "node 22");
    }

    #[test]
    fn deleted_or_foreign_pod_is_not_station() {
        let mut all = pods(&[("ws-4-0", true), ("aga-core", true), ("ws-x", true)]);
        all["items"][0]["metadata"]["deletionTimestamp"] = "2027-01-01T00:00:00Z".into();
        assert_eq!(ready(&all), []);
    }

    #[tokio::test]
    async fn station_deleted_by_stand_command_disappears_from_list() {
        let f = empty().await;
        f.in_cluster(&pods(&[("ws-1", true), ("ws-4-0", true)]));
        f.refresh().await;
        let bob = human(&f.chats, "bob").await;
        let team = f.platform.create_team("team", ALICE).await.unwrap();
        let project_id = f.platform.create_project("app", team).await.unwrap();
        f.chats.set_station_team(4, team).await.unwrap();
        f.chats.grant_folder(4, bob, "/work").await.unwrap();
        let app = Publication {
            name: "shop".into(),
            project_id,
            workstation_id: 4,
            port: 3000,
        };
        f.platform.publish(&app, false).await.unwrap();

        f.in_cluster(&pods(&[("ws-1", true)]));
        let done = forget(&f.platform, &f.chats, "ws-4").await.unwrap();
        assert_eq!(done, "Станция ws-4 убрана из aga.");
        assert_eq!(f.refresh().await, [(1, "ws-1".to_string(), None)]);
        // Ссылка на неё больше никуда не ведёт, и в истории проекта видно почему.
        assert_eq!(f.platform.publications().await.unwrap(), []);
        let history = f.platform.project_history(project_id).await.unwrap();
        let last = &history[0];
        assert_eq!(last.action, ProjectAction::AppUnpublished);
        assert_eq!(last.actor_name, "владелец кластера");
        assert_eq!(last.detail, "shop (ws-4:3000)");
        // Повтор команды — не ошибка.
        let again = forget(&f.platform, &f.chats, "ws-4").await.unwrap();
        assert!(again.contains("уже нет"), "{again}");
    }
}
