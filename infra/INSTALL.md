# Установка aga в кластер Kubernetes

Ставится в любой кластер — k3s, kubeadm, облачный — одной командой из рабочей копии:
`make install` собирает образы на вашей машине, отдаёт их кластеру и ставит Helm-чарт
(`infra/chart`). Готовых образов и чарта в интернете нет. Локальный стенд для
разработки — другое: `make up`, см. `README.md`.

## Что нужно
- **На вашей машине:** этот репозиторий, Docker, kubectl, Helm, 10 ГБ на диске. Первая
  сборка — минуты.
- **Kubernetes 1.27+**, права создать namespace и всё внутри него. Домен
  кластера — `cluster.local`.
- **Ingress-контроллер** — любой: Traefik, nginx, HAProxy.
- **Диск узла или блочный том** (local-path в k3s, EBS, Longhorn). Сетевая папка (NFS)
  не подходит: на ней портится SQLite.
- **CNI, который применяет NetworkPolicy:** Calico, Cilium, k3s из коробки. Flannel сам по
  себе их молча игнорирует — станции увидели бы сеть кластера.
- **Разрешение на привилегированные поды** — ими работают станции.
- **Домен и сертификат.** По http не работает микрофон, а пароли идут открытым текстом.
- **Память:** без станций — около 0,5 ГБ, станция — от 256 МБ до своего предела (2 ГБ).
  Архитектура — amd64 или arm64, у узлов та же, что у вашей машины.

Одна aga — один namespace, реплика у каждой службы одна: БД — SQLite на томе.

## Безопасность станций
Станция — привилегированный под со своим Docker. Root на ней — у бота-админа, а зовёт
его любой, кто пишет в чате проекта; root на станции — это root на узле. Если в кластере
есть что-то кроме aga, дайте станциям отдельный узел или виртуальную машину:

```bash
kubectl label node <узел> aga=stations
kubectl taint node <узел> aga=stations:NoSchedule
```

```yaml
stations:
  nodeSelector: {aga: stations}
  tolerations:
    - {key: aga, value: stations, effect: NoSchedule}
```

## Установка
1. **DNS.** Три имени — на ingress кластера: `aga.example.com`, `api.aga.example.com`,
   `pub-sub.aga.example.com`.
2. **Настройки** — `values.yaml`, хранить его стоит рядом с другими настройками
   кластера. Всё, что можно задать, с пояснениями — `infra/chart/values.yaml`.

   ```yaml
   domain: aga.example.com
   ingress:
     tls:
       # С cert-manager. Без него уберите строку и создайте Secret `aga-tls` сами.
       clusterIssuer: letsencrypt
   ```
3. **Поставить.** Контекст — из `kubectl config get-contexts`:

   ```bash
   make install CONTEXT=home VALUES=values.yaml NODES="root@10.0.0.5"
   ```

   `NODES` — узлы, на которых будет работать aga: образы загрузятся на них по SSH (нужен
   root или sudo без пароля; на узле k3s или containerd). Другие варианты:
   - `NODES=local` — кластер на этой же машине;
   - `REGISTRY=registry.example.com/aga` вместо `NODES` — через свой реестр, после
     `docker login`. Закрытому реестру нужен ещё `images.pullSecrets`.

   Чтобы не повторять, запишите `CONTEXT`, `VALUES` и `NODES` в `.env`.
4. **Сразу создать первого админа** — на странице входа. Пока его нет, админом станет
   любой, кто откроет её раньше вас.
5. **Проверка** станций идёт в конце установки, повторить её —
   `helm test aga -n aga --logs`. Не прошло «закрыт API кластера» или «закрыт
   Centrifugo» — CNI не применяет NetworkPolicy: пускать в такую aga людей нельзя.
6. **Настроить** — стартовый экран проведёт по шагам: LLM, бот, команда, проект.

`make seed` сюда не относится: это тестовые данные с известными паролями, и он стирает БД.

## Особенности кластеров
- **k3s на этой же машине:** `KUBECONFIG=/etc/rancher/k3s/k3s.yaml make install
  CONTEXT=default NODES=local VALUES=values.yaml`.
- **Узлов несколько, а образы — не на всех:** ограничьте aga этими узлами — `nodeSelector` и
  `stations.nodeSelector`.
- **k3s (Traefik).** Traefik обрывает запрос, который принимал дольше 60 секунд: большой
  файл или пуш по медленной сети не пройдёт. Предел поднимает файл
  `/var/lib/rancher/k3s/server/manifests/traefik-config.yaml` на сервере k3s:

  ```yaml
  apiVersion: helm.cattle.io/v1
  kind: HelmChartConfig
  metadata:
    name: traefik
    namespace: kube-system
  spec:
    valuesContent: |-
      ports:
        websecure:
          transport:
            respondingTimeouts:
              readTimeout: 600s
  ```
- **nginx.** Нужные аннотации (размер тела, таймауты) уже в чарте. Другому контроллеру
  свои задают `ingress.annotations`.
- **TLS снимает прокси или туннель перед кластером:** `ingress.tls.enabled: false`, а
  `scheme` остаётся `https` — это адрес в браузере.
- **Без домена, посмотреть:** `scheme: http`, `ingress.tls.enabled: false` и имена в
  `/etc/hosts`.
- **Адреса подов или узлов не из приватных сетей:** допишите их в
  `stations.network.blocked`, иначе они открыты станциям.
- **DNS не в `kube-system` или NodeLocal DNSCache:** разрешите его в
  `stations.network.extraEgress`, иначе станции останутся без интернета.
- **Чарт ставит не `make install`, а ArgoCD, Flux или вы сами:** `make images` (те же `NODES`
  или `REGISTRY`) соберёт и отдаст образы и напечатает их имена для values. Namespace нужна
  метка `pod-security.kubernetes.io/enforce=privileged`. ArgoCD и другим, кто ставит через
  `helm template`, создайте Secret сами и укажите `secrets.existingSecret`: случайные
  секреты чарта менялись бы при каждой синхронизации.

  ```bash
  kubectl -n aga create secret generic aga-own \
    --from-literal=centrifugo-api-key="$(openssl rand -hex 32)" \
    --from-literal=centrifugo-secret="$(openssl rand -hex 32)" \
    --from-literal=s3-access-key="$(openssl rand -hex 16)" \
    --from-literal=s3-secret-key="$(openssl rand -hex 32)"
  ```

## По желанию
- **Публикация приложений со станций.** `apps.url: https://apps.example.com` — домен
  отдельный от домена aga, DNS `*.apps.example.com` — на ingress. Сертификат нужен на
  `*.apps.example.com`: cert-manager выпускает такой только по DNS-01
  (`apps.ingress.tls.clusterIssuer`).
- **Вход через Keycloak.** `sso.enabled`, `sso.issuer`, `sso.clientSecret`. В realm — роли
  `participant` и `admin`, у клиента redirect URI
  `https://api.aga.example.com/auth/callback`. Первый админ — пользователь с ролью `admin`.
- **Голос.** Проще всего — подключение на странице «LLM». Своё распознавание (Whisper на
  CPU, до 3 ГБ памяти): `kubectl apply -f infra/k8s/llm/whisper.yaml` и в values

  ```yaml
  speech:
    url: http://whisper.whisper.svc.cluster.local:8000/v1
    model: deepdml/faster-whisper-large-v3-turbo-ct2
  ```

## Дальше
- **Ещё станция:** увеличьте `stations.count`. Меньше — исчезает последняя; чтобы aga о
  ней забыла: `kubectl -n aga exec deploy/aga-core -c aga -- /app/aga forget-station ws-3`.
  Файлы станции остаются на томе `data-ws-3`, пока вы его не удалите.
- **Обновление:** `git pull` и та же `make install`. Схему БД новая версия обновит сама, при
  старте. Новый образ станции пересоздаёт станции: файлы в `/work` остаются, а пакеты,
  поставленные ботом-админом, — нет.
- **Под ждёт образ (`ErrImagePull`):** образа на этом узле нет — узел новый или образ
  вытеснен, когда кончалось место. Повторите `make install`: он загрузит недостающее.
- **Админ забанен.** Пять неверных паролей подряд закрывают вход, и снять бан с
  единственного админа в самой aga некому:
  `kubectl -n aga exec deploy/aga-core -c aga -- /app/aga unban <логин>`.
- **Резервные копии aga не делает.** Её данные: том `aga-data` (БД, git проектов), том
  `aga-s3-data` (файлы) и Secret `aga-secrets`. Том `aga-data` — целиком и остановив aga
  (`kubectl -n aga scale deploy/aga-core deploy/aga-agent --replicas=0`) или снимком тома:
  последние записи лежат не в `trace.db`, а рядом, в `trace.db-wal`. В копии — ключи LLM
  и секреты проектов открытым текстом.
- **Удаление:** `helm uninstall aga -n aga`. Тома и Secret остаются, и новая установка в тот
  же namespace их подхватит. Стереть всё — `kubectl delete namespace aga`.
